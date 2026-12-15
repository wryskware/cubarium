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

pub mod aside;
pub mod census;
mod cover;
#[cfg(test)]
mod guard_tests;
#[cfg(test)]
mod books_indep_tests;
mod radix;
mod resident;

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Result, ensure};

use super::super::Gpu;
use super::super::life_feed::LifeDraw;
pub use super::super::life_feed::HiddenPlant;
use super::super::mesh_core::ViewPlanes;
use super::super::shader::{self, Specialization};
use super::super::voxel::VoxelRenderer;
use super::CoreView;
use super::camera::transform;
use super::life;
use crate::fine::{self, FineStyle, LodLook, LodState, Model, ModelSwap, StyleFade, appear, ideal_level};
use crate::frig::Rig;

const FINE: &str = include_str!("../../../shaders/rcore_fine.wgsl");

/// The pass's WGSL: `voxel.wgsl`, `rcore.wgsl` (regrouped as the life passes'), the shared
/// block, SENSOR's record (`rcore_sensor_record.wgsl`), then `rcore_fine.wgsl`.
pub fn fine_source() -> Result<String> {
    let source = format!("{}\n{}\n{}\n{}\n{}", shader::compose("voxel.wgsl")?, life::regrouped(false), life::LIFE, life::SENSOR_RECORD, FINE);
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
    /// GLOW-HAZE: its glow's strength in the bloom, at least 1 (its species'
    /// `render.fine.plant_glow_haze`; 1 for every species not listed): the bloom takes its glow
    /// times this, its faces drawn as before.
    pub haze: f32,
    /// The fine model's share of the plant layer's dither, 0..1. Its coarse cells
    /// take the remaining samples. This share travels with the draw.
    pub handover: f32,
    /// FINE-ROWS: a revision of what a settled draw's row is made from, 0 for none. A maker
    /// that sets one promises that two instances with the same key and the same revision have
    /// bit-equal `root`, `plant`, `top` and morph (bar `glow`, `haze`, `handover` and the later
    /// states' clocks), and never gives the same revision to other values in the process. The
    /// pass then keeps a settled row whose revision, model, lap, level, quarter, exponent and
    /// haze match, without comparing the rest (`EntryRows::plants`); with 0 it
    /// compares everything, as before.
    pub rev: u64,
}

impl PlantMorph {
    /// One state standing as it is (no change under way): look row `look`, fills `fill`.
    pub fn standing(look: u32, fill: [u32; 4]) -> PlantMorph {
        let mut states = [MorphState::default(); MORPH_STATES];
        states[0] = MorphState { look, weight: 1.0, model_state: 0, fill, since: 1.0e6 };
        PlantMorph { states, count: 1, stride: 1, thins: false, id: 0, top: 1.0, radius: 1.0, glow: 1.0, haze: 1.0, handover: 1.0, rev: 0 }
    }

    /// Its newest state.
    pub fn newest(&self) -> MorphState {
        self.states[usize::from(self.count.clamp(1, MORPH_STATES as u8)) - 1]
    }

    /// A single-shape model can merge foliage. A fill change, even one
    /// interrupted by a return to the original fill, gives each fine voxel
    /// its own growth clock. Models with multiple shapes merge only fixed faces.
    fn can_draw_quads(&self, [x, y, z]: [f32; 3]) -> bool {
        // The placed root, including the lap shift, must lie on the world grid
        // for the whole quad to sample one terrain cell after a quarter turn.
        if x.abs().fract() != 0.5 || y.fract() != 0.0 || z.abs().fract() != 0.5 {
            return false;
        }
        let n = usize::from(self.count.clamp(1, MORPH_STATES as u8));
        !self.thins || self.stride > 1 || self.states[1..n].iter().all(|s| s.fill == self.states[0].fill)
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
    /// FINE-PLANTS-6: seconds a change's glow takes to come on: the plant shade eases each
    /// state's glow share over it. FINE-GLOW: the far model's `[light] colour_fade_s`, over
    /// which a stand's coarse cells blend their glow (`life_rows.wgsl`'s `blendRows`).
    pub glow_fade_s: f32,
}

impl Default for PlantTiming {
    fn default() -> PlantTiming {
        PlantTiming { window: 1.65, grow_s: 0.35, jitter: 0.3, centre_out: false, glow_fade_s: 4.0 }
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

/// **LIVE-WARM-2: the fine pass's CPU wall of its last frame**, measured with `Instant` on
/// the calling thread and its helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineCpu {
    /// The whole prepare: picks, culls, uploads, LIVE's jobs and its finish.
    pub prepare_ms: f64,
    /// LIVE's arm made on this frame (0 on the others).
    pub live_build_ms: f64,
    /// LIVE's finish: its rows and jobs uploaded, its passes encoded and submitted.
    pub live_finish_ms: f64,
    /// FINE-PREP: the prepare's stages, µs: setup (books, order, tiles), the instance walk,
    /// keep-nearest and sort, draws and entries, the sun's casts, uploads and bind group,
    /// the plants without fine replacements, final indirect upload and sun plan.
    pub stage_us: [u32; 8],
    /// Parts of the instance walk in µs. Helper projections and any wait
    /// for cover, ordered resolution before the meadow, then the meadow.
    /// Time shared with helpers counts only toward ordered resolution.
    pub walk_us: [u32; 3],
    /// Parts of draws and entries in µs. Resident patch refresh, plant
    /// rows, other copy references, then facing tests and camera commands.
    /// The copy references are prepared before the plant rows. Helper time
    /// overlapping those rows counts only toward plant rows.
    pub draws_us: [u32; 4],
    /// Overlapping wall times in µs, already included in walk_us and draws_us.
    /// `[0..4]` Projection phase (includes setup and cover snapshot or walk),
    /// exposed cover wait, cover start from ordered resolution's start, cover work.
    /// `[4..8]` Camera A/B start from scope entry, A/B work, tree work
    /// (both filling plant rows and recording commands), exposed wait.
    /// Each wait runs from caller work ending to scope exit. Skipped scopes
    /// leave their slots zero (the projection phase is always measured on a new frame).
    pub fine_helper_us: [u32; 8],
    /// FINE-PREP: the frame was the last one again (nothing it is made from changed).
    pub reused: bool,
    /// FINE-MOVE: cover bricks' rows made again this frame (their place or model changed),
    /// and the bricks the cover walk took (the rest walked one by one, as before).
    pub rows_made: u32,
    pub cover_walked: u32,
    /// Full camera plant entries expanded, entries uploaded (including gaps
    /// between nearby edits), and queue writes touching those entries.
    pub plant_rows_made: u32,
    pub plant_rows_sent: u32,
    pub plant_writes: u32,
    /// Growth chains require full entries. Handovers and candle values update separately.
    pub plant_growth: u32,
    pub plant_glow: u32,
    pub plant_handover: u32,
    /// FINE-ROWS: settled plant rows whose inputs were compared or built in full this frame
    /// (new, their model put again, a revision changed or none), and growth rows (always
    /// built): the rest kept their rows by revision. With the check on
    /// (`CUBARIUM_FINE_ROWS_CHECK`, and in tests), the rows kept by revision that were also
    /// compared in full and found unchanged.
    pub plant_rows_checked: u32,
    pub plant_rows_verified: u32,
}

/// What the last frame drew.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineStats {
    /// Instances drawn (in view on some lap), entries (instance-laps-layers) and draws.
    pub instances: u32,
    pub entries: u32,
    pub draws: u32,
    /// FINE-CAP: the camera's candidate entries before the cap ([`max_entries`]) kept the
    /// nearest; `candidates - entries` were left out (the sun's casts not counted).
    pub candidates: u32,
    /// PIC-FINE: the draw calls the camera's layers and the sun map record for them (a
    /// multi-draw one, a direct draw one a chunk of [`QUAD_CHUNK`] faces).
    pub calls: u32,
    /// PIC-FINE: instances passed over with their ground tile (out of view), not tested one
    /// by one.
    pub passed: u32,
    /// Instances in view by the level they show, and how many were mid-fade.
    pub per_level: [u32; 8],
    pub fading: u32,
    /// Faces submitted (entries times their level's faces; FINE-DIRS: of the directions each
    /// can show the camera), and every face of the entries' levels (`faces_whole`).
    pub faces: u64,
    pub faces_whole: u64,
    /// FINE-DIRS: the indirect records the frame's multi-draws hold (camera layers, plant layer
    /// and sun map).
    pub records: u32,
    /// Instances left out because their figure is absent or the instance cap was reached.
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
    /// FINE-DIRS: every face of the casts' levels (`cast_faces`: those facing the sun).
    pub cast_faces_whole: u64,
    /// FIGURE-WHY: the bytes the frame's preparation uploaded (entries, bones, the sun map's
    /// uniform, the plant cells without fine replacements; LIVE's own uploads not included).
    pub upload_bytes: u64,
    /// PLANT-CAP: the grown plants' candidate entries (of `candidates`) and the plants
    /// (slots) they belong to, the entries drawn into the plant layer and their plants, and
    /// the plants with candidates the caps left out (each drawn by its coarse cells instead).
    pub plant_candidates: u32,
    pub plant_entries: u32,
    pub plants_seen: u32,
    pub plants_drawn: u32,
    pub plants_cut: u32,
    /// PLANT-CAP-2: the faces the plant layer's draws submitted (of `faces`).
    pub plant_faces: u64,
    /// PLANT-CAP-2: of the grown plants' layer-A candidate entries (before any cap), the faces
    /// of the copy each plant is seen nearest on alone (what drawing only that copy fine would
    /// submit).
    pub plant_nearest_copy_faces: u64,
    /// CULL-SIZE: the entries the oracle left out of this list ([`census::Oracle`]), and the
    /// parts of it (static, dynamic) made while it was armed that were not the list counted.
    pub oracle_skipped: u32,
    pub oracle_refused: u32,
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
/// Contiguous quads at the start of the shared index buffer. Longer runs draw in chunks.
const QUAD_CHUNK: u32 = 1 << 16;
/// Up to this many faces on either side of a gap can share an indirect record.
const PAIR_RUN: u32 = 256;
const PAIR_GAP: u32 = 256;

/// After the contiguous prefix, skip one face, write a block of quads, skip two faces,
/// write another block, and so on. Each block also serves as the left side of the next
/// gap. The last PAIR_RUN quads of the prefix serve as the left side of gap one.
fn quad_indices() -> Vec<u32> {
    let quad = |f: u32| [0, 1, 2, 0, 2, 3].map(|k| 4 * f + k);
    let mut indices = Vec::with_capacity(((QUAD_CHUNK + PAIR_RUN * PAIR_GAP) * 6) as usize);
    indices.extend((0..QUAD_CHUNK).flat_map(quad));
    let mut end = QUAD_CHUNK;
    for gap in 1..=PAIR_GAP {
        let start = end + gap;
        end = start + PAIR_RUN;
        indices.extend((start..end).flat_map(quad));
    }
    indices
}

/// The entries (instance x lap x level) one frame draws by default; past them the nearest are
/// kept and the farthest left out ([`Cands::order`]).
pub(super) const DEFAULT_MAX_ENTRIES: usize = 65536;
/// FINE-CAP: the most entries the cap may be raised to (64 MiB of entries; FINE-PLANTS' entries
/// are [`ENTRY_BYTES`] each, so the entries' binding stays under the device's 128 MiB).
const MAX_ENTRIES_LIMIT: usize = ((64 << 20) / ENTRY_BYTES) as usize;
// lifeFigSample stores the low 7 bits of the zero-based slot plus one in R8Uint.
// The upper 11 bits are exact integers in the otherwise unused RGBA16F alpha.
const _: () = assert!(crate::figures::MAX_FIGS + MAX_ENTRIES_LIMIT <= 1 << 18);
/// Each camera plant has a 16-bit dimming factor in its own aligned word.
/// The plant shade sees this prefix through pfArena. The ordinary entry
/// binding starts past it. The offset is a multiple of 256 for WebGPU.
const CANDLE_BYTES: u64 = PLANT_ENTRIES as u64 * 4;

/// FINE-PLANTS-6: **one arena holds candles, entries and the models** in
/// slots of 8 bytes (a face's). The first [`entry_slots`] hold the candle
/// prefix and [`max_entries`] entries. Model faces and palette rows follow
/// wherever [`Slots`] puts them, a palette row four slots from a multiple of four
/// ([`PAL_ALIGN`]). The pass binds it three times (its faces, its entries' range, its palette
/// rows: `rcore_fine.wgsl` as before); the plant pass binds it once (`rcore_plant_fine.wgsl`'s
/// `pfArena`), so its jobs and shade stay within the shared device's 13 storage buffers a stage.
pub(super) fn entry_slots() -> u32 {
    ((CANDLE_BYTES + max_entries() as u64 * ENTRY_BYTES) / 8) as u32
}
/// A palette row's slots (32 bytes), and the multiple its first slot is.
pub(super) const PAL_ALIGN: u32 = 4;
/// FINE-PLANTS-3: the entries a grown plant's sample can name (`rcore_fine.wgsl`'s
/// `finePlantSample` keeps 14 bits of its entry, `rcore_plant_fine.wgsl`'s `PF_MAX_ENTRIES`).
/// Grown plants' keys sort before every other ([`Cands::pack_plant`]), so their entries come
/// first; one past this many is not drawn into the plant layer.
pub const PLANT_ENTRIES: u32 = 1 << 14;

/// The coarse pass skips exactly the Bayer ranks whose centres fall in
/// the fine levels' combined interval [0, alpha). Equality stays coarse.
fn handover_word(slot: u32, alpha: f32) -> u32 {
    let samples = (alpha * 16.0 - 0.5).ceil() as u32;
    slot << 8 | samples
}

/// FINE-CAP: the entries one frame can draw: [`DEFAULT_MAX_ENTRIES`], or the environment's
/// `CUBARIUM_FINE_ENTRIES` (read once a process) for comparing caps. The entries buffer, the
/// fine figure slots and the sun's casting-plant words are all sized from it.
pub(super) fn max_entries() -> usize {
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = std::env::var("CUBARIUM_FINE_ENTRIES").ok();
        let cap = entries_cap(raw.as_deref());
        if raw.is_some() {
            eprintln!("cubarium render core: fine entries cap {cap} (CUBARIUM_FINE_ENTRIES)");
        }
        cap
    })
}

/// The cap a `CUBARIUM_FINE_ENTRIES` value asks for: a whole number from 1 to
/// [`MAX_ENTRIES_LIMIT`] (clamped), anything else the default.
fn entries_cap(raw: Option<&str>) -> usize {
    raw.and_then(|s| s.trim().replace('_', "").parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map_or(DEFAULT_MAX_ENTRIES, |n| n.min(MAX_ENTRIES_LIMIT))
}
/// COVER-FAULTS: the fine instances one frame can draw, in figure slots of their own past the
/// animals' (the life pass's figure buffer holds both, `life.rs`). They used to share
/// [`crate::figures::MAX_FIGS`] with every animal of the frame, in view or not: World 5's ~1,230
/// animals left 820, and a wide or low view's cover bricks past them were left out in list
/// order, so whole rectangles of moss and grass drew as flat paint, near ones too. Every drawn
/// instance takes at least one entry, so more slots than [`max_entries`] would never fill.
pub(super) fn fine_figs() -> usize {
    max_entries()
}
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
    /// the plant pass names its face from there). y selects quad words (1) or faces (0).
    face: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<EntryGpu>() as u64 == ENTRY_BYTES);

/// FINE-PLANTS-4: a grown plant's entry words (`rcore_fine.wgsl`'s `FineEntry.grown`): [0] its
/// flags (1 grown, 2 thins, bits 4-7 its states, 8-11 its model's), its id (low,
/// high), the order's bit with the glow's dimming above bit 16; [1] the pass's window, grow
/// seconds and jitter, and its top; [2] its reach, the glow's ease (FINE-PLANTS-6) and the glow's
/// strength in the bloom (GLOW-HAZE, at least 1); [3 + k] state k's seconds since its change
/// began, colour weight, look's first palette row (absolute: `pal` and the state's look row,
/// past the model's palette `pal` alone) and model state; [7 + k] state k's fills.
fn grown_words(m: &PlantMorph, pal: i32, palette: usize, t: &PlantTiming) -> [[u32; 4]; GROWN_WORDS] {
    let f = f32::to_bits;
    let n = usize::from(m.count.clamp(1, MORPH_STATES as u8));
    let mut out = [[0u32; 4]; GROWN_WORDS];
    out[0] = [
        1 | u32::from(m.thins) << 1 | (n as u32) << 4 | u32::from(m.stride.clamp(1, MORPH_STATES as u8)) << 8,
        m.id as u32,
        (m.id >> 32) as u32,
        // The glow's dimming (1 less the glow, 16 bits) above the order's bit: zero, steady.
        u32::from(t.centre_out) | glow_bits(m.glow) << 16,
    ];
    out[1] = [f(t.window.max(0.0)), f(t.grow_s.max(0.0)), f(t.jitter.clamp(0.0, 1.0)), f(m.top)];
    out[2] = [f(m.radius), f(t.glow_fade_s.max(0.0)), f(if m.haze > 1.0 { m.haze } else { 1.0 }), 0];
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

/// A candle's dimming is `1 - glow` in 16 bits (0 steady). `plantFineFace` in
/// `rcore_plant_fine.wgsl` reads it from the separate per-entry candle buffer.
fn glow_bits(glow: f32) -> u32 {
    ((1.0 - glow.clamp(0.0, 1.0)) * 65535.0).round() as u32
}

#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct FinePush {
    k: [i32; 4],
    /// LAYER-B-RECT: the screen pixel the layer's texel (0, 0) stands for (x, y); COVER-GUARD:
    /// z, the picture's layered focal length ([`FineFrame::focal`], its `f32` bits).
    origin: [i32; 4],
}

/// One level of a model on the device.
#[derive(Clone, Copy, Debug)]
struct LevelGpu {
    /// Its first face in the pass's face buffer, its face count, and its first skin record in
    /// the skin buffer (-1: not skinned).
    first: u32,
    faces: u32,
    skin: i32,
    /// FINE-DIRS: where each direction's faces start, from `first` ([`fine::direction_spans`]).
    spans: [u32; 7],
    /// FINE-DIRS: its box, voxels (what an entry's directions are told from).
    dims: [u32; 3],
    /// QUAD-MERGE: its first quad word in the face buffer counted in words (two a face slot,
    /// after its faces), its quads (0: none) and where each direction's start, from
    /// `quad_first` ([`fine::quad_spans`]).
    quad_first: u32,
    quads: u32,
    quad_spans: [u32; 7],
}

struct ModelGpu {
    levels: Vec<LevelGpu>,
    /// Packed dimensions and column support for resident ground cover. Replacing
    /// a model drops these even when the new faces fit the same arena slots.
    cover_bounds: std::sync::OnceLock<resident::CoverBounds>,
    /// Joint and face bounds, made only when the tile mask needs them. Layered
    /// ground cover projects its grids directly, even on the first frame.
    bounds: Option<Vec<super::vine_bounds::ModelBounds>>,
    palette: u32,
    /// COVER-WIRE: the face and palette slots it holds from `face_at` and `palette`
    /// ([`FinePass::put_model`] writes a model that fits them in place; PIC-FINE: one that
    /// does not gives them back to the arena and takes slots elsewhere).
    face_at: u32,
    face_room: u32,
    palette_room: u32,
}

impl ModelGpu {
    fn new(levels: Vec<LevelGpu>, (face_at, face_room, palette, palette_room): (u32, u32, u32, u32)) -> Self {
        Self { levels, cover_bounds: Default::default(), bounds: None, palette, face_at, face_room, palette_room }
    }

    /// FINE-BOOKS C3: its place in the arena, for a mirror (the bounds made again there).
    fn copy(&self) -> Self {
        Self::new(self.levels.clone(), (self.face_at, self.face_room, self.palette, self.palette_room))
    }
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
    /// Sum of the free lengths, kept as ranges are taken and given back.
    free_slots: u32,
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
        u64::from(self.free_slots)
    }

    /// `n` slots in a row (the shortest free range that holds them, its start), or `None`.
    /// Nothing is taken for `n` = 0.
    pub(super) fn take(&mut self, n: u32) -> Option<u32> {
        self.take_aligned(n, 1)
    }

    /// FINE-PLANTS-6: `n` slots in a row from a multiple of `align` (its start), or `None`;
    /// the slots before that start and past the `n` stay free. Nothing is taken for `n` = 0.
    pub(super) fn take_aligned(&mut self, n: u32, align: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        // Select the same best fit with padding, but split the range just once.
        let &(_, start) = self.by_len.range((n.checked_add(align - 1)?, 0)..).next()?;
        let at = start.next_multiple_of(align);
        self.take_from(start, at, n);
        Some(at)
    }

    /// Take exactly `at..at + n` inside the free range beginning at `start`.
    fn take_from(&mut self, start: u32, at: u32, n: u32) {
        let len = self.free.remove(&start).expect("free range");
        self.by_len.remove(&(len, start));
        self.free_slots -= n;
        let end = start + len;
        debug_assert!(start <= at && at + n <= end);
        if start < at {
            self.insert(start, at - start);
        }
        if at + n < end {
            self.insert(at + n, end - (at + n));
        }
    }

    /// Undo a give, even when the released slots joined neighbours on both sides.
    fn reclaim(&mut self, at: u32, n: u32) {
        if n > 0 {
            let (&start, _) = self.free.range(..=at).next_back().expect("released range");
            self.take_from(start, at, n);
        }
    }

    /// Slots `at..at + n` free again, joined to the free ranges either side.
    pub(super) fn give(&mut self, at: u32, n: u32) {
        if n == 0 {
            return;
        }
        self.free_slots += n;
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
    /// For a draw using quads this offset and its spans count quad words.
    first_face: u32,
    /// Faces submitted per entry. The whole level always has spans[6] faces.
    faces: u32,
    skin: i32,
    first: u32,
    count: u32,
    /// FINE-DIRS: its level's direction spans and box ([`LevelGpu`]), and the directions its
    /// entries can show (a bit a face number, [`entry_dirs`]): only those faces are submitted.
    spans: [u32; 7],
    dims: [u32; 3],
    dirs: u8,
}

impl Draw {
    /// A draw of level `l`'s faces for entries `first..first + count`, every direction.
    fn of(l: &LevelGpu, b: bool, plant: bool, first: u32, count: u32) -> Draw {
        Draw { b, plant, first_face: l.first, faces: l.faces, skin: l.skin, first, count, spans: l.spans, dims: l.dims, dirs: fine::ALL_DIRS }
    }

    /// FINE-DIRS: the runs of its level's faces it submits (from `first_face`).
    fn runs(&self) -> impl Iterator<Item = std::ops::Range<u32>> + '_ {
        fine::direction_runs(&self.spans, self.dirs)
    }

    /// Count the selected spans without finding contiguous runs until recording.
    fn drawn(&self, dirs: u8) -> u32 {
        fine::DIR_ORDER.iter().enumerate().map(|(j, &face)| {
            u32::from((dirs >> face) & 1) * (self.spans[j + 1] - self.spans[j])
        }).sum()
    }

    /// The draw calls a direct recording takes (a call a chunk of [`QUAD_CHUNK`] faces a run).
    fn chunks(&self) -> u32 {
        self.runs().map(|r| (r.end - r.start).div_ceil(QUAD_CHUNK)).sum()
    }
}

/// Keep camera order, splitting each model/level/layer run wherever the entries
/// switch between quad words and raw faces. Do this even without direction culling.
fn camera_draws<'a>(order: &'a [(u64, u32)], models: &'a [ModelGpu], plant_room: u32,
    plant_quads: impl Fn(usize) -> bool + 'a) -> impl Iterator<Item = Draw> + 'a {
    let room = plant_room as usize;
    let mut end = 0;
    std::iter::from_fn(move || {
        while let Some(&(key, _)) = order.get(end) {
            let first = end;
            let (m, level, b) = Cands::unpack(key);
            let l = &models[m].levels[level as usize];
            let plant = Cands::is_plant(key);
            let merged = |i| plant && l.quads > 0 && i < room && plant_quads(i);
            let quads = merged(first);
            end += 1;
            while end < order.len() && order[end].0 == key && merged(end) == quads {
                end += 1;
            }
            let limit = if plant { end.min(room) } else { end };
            if limit <= first || l.faces == 0 {
                continue;
            }
            let draw = Draw::of(l, b, plant, first as u32, (limit - first) as u32);
            return Some(if quads {
                Draw { first_face: l.quad_first, faces: l.quads, spans: l.quad_spans, ..draw }
            } else {
                draw
            });
        }
        None
    })
}

/// **FINE-DIRS: what a fine face turns toward to be drawn**: the eye at a point (a perspective
/// camera: `rcore_life.wgsl`'s `lifeFacing`, `life.eye.w` 1), or along a direction (a parallel
/// camera, `life.eye.w` 0; the sun map's `rcFineSunVert`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Toward {
    Eye([f32; 3]),
    Along([f32; 3]),
    /// FINE-BOOKS C4: any eye within the radius of the point (a guarded list's, [`Guard`]).
    Ball([f32; 3], f32),
}

impl Toward {
    /// The eye and the ball's radius round it (an exact eye's: zero), toward a point.
    fn eye_ball(self) -> Option<([f32; 3], f32)> {
        match self {
            Toward::Eye(eye) => Some((eye, 0.0)),
            Toward::Ball(eye, r) => Some((eye, r)),
            Toward::Along(_) => None,
        }
    }

    /// The camera's, as `life.rs`'s `life_block` gives it to `lifeFacing`.
    fn camera(view: &CoreView) -> Toward {
        let m = view.view_proj;
        if m[0][3] == 0.0 && m[1][3] == 0.0 && m[2][3] == 0.0 {
            let d = view.rays.dir;
            Toward::Along([-d[0], -d[1], -d[2]])
        } else {
            let e = view.rays.origin;
            Toward::Eye([e[0], e[1], e[2]])
        }
    }
}

/// **FINE-DIRS: the directions entry `e`'s faces can show** toward `toward` (a bit a face
/// number, as [`fine::word_face`]), its level's box `dims` voxels from `e.origin`. A direction
/// is left out only when every face of it fails the shader's facing test (its normal turned
/// from the eye, or the sun) wherever in the box it lies: toward a point, a + face is left out
/// when the point (in the model's frame) is at or below the box's low side, a - face at or past
/// its high side (the eye inside the box's span along an axis keeps both); along a direction,
/// by the sign of the direction in the model's frame (an edge-on direction keeps both). An entry
/// posed by bones (each face turned by its own), or whose axes are not one rotation and scale,
/// shows all six; a swaying plant (its faces moved along the world's x by its tip, which only
/// the device knows) keeps both directions of every axis with an x part toward a point.
fn entry_dirs(e: &EntryGpu, dims: [u32; 3], toward: Toward) -> u8 {
    if e.k[0] >= 0 {
        return fine::ALL_DIRS;
    }
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let axes = [e.ax, e.ay, e.az].map(|a| [a[0], a[1], a[2]]);
    let s2 = dot(axes[0], axes[0]);
    let tol = 1e-4 * s2;
    let rigid = s2 > 0.0 && s2.is_finite() && (0..3).all(|i| (dot(axes[i], axes[i]) - s2).abs() <= tol && dot(axes[i], axes[(i + 1) % 3]).abs() <= tol);
    if !rigid {
        return fine::ALL_DIRS;
    }
    let mut dirs = 0u8;
    match toward.eye_ball() {
        None => {
            let Toward::Along(d) = toward else { unreachable!("only a direction has no eye") };
            let eps = 1e-5 * (dot(d, d) * s2).sqrt();
            for (i, a) in axes.iter().enumerate() {
                let l = dot(*a, d);
                if l > -eps {
                    dirs |= 2 << (2 * i);
                }
                if l < eps {
                    dirs |= 1 << (2 * i);
                }
            }
        }
        Some((eye, ball)) => {
            let rel = [eye[0] - e.pos[0], eye[1] - e.pos[1], eye[2] - e.pos[2]];
            let sway = e.sway[2] > 0.5;
            // FINE-BOOKS C4: an eye anywhere in the ball: its distance along an axis moves by
            // the radius, in the model's units the radius over the axes' scale.
            let pad = if ball > 0.0 { ball / s2.sqrt() } else { 0.0 };
            for (i, a) in axes.iter().enumerate() {
                let l = dot(*a, rel) / s2;
                let lo = e.origin[i];
                let hi = lo + dims[i] as f32 * e.pos[3];
                let free = sway && a[0] != 0.0;
                if free || l + pad > lo {
                    dirs |= 2 << (2 * i);
                }
                if free || l - pad < hi {
                    dirs |= 1 << (2 * i);
                }
            }
        }
    }
    dirs
}

/// **FINE-DIRS: `draws` with each one's directions told from its entries** ([`entry_dirs`]
/// toward `toward`), cut where they change (runs of its entries, in their order, showing the
/// same directions); a draw left with no faces is dropped.
fn split_by_dirs(draws: Vec<Draw>, entries: &[EntryGpu], toward: Toward) -> Vec<Draw> {
    split_with(draws, |i, dims| entry_dirs(&entries[i], dims, toward))
}

fn split_with(draws: impl IntoIterator<Item = Draw>, directions: impl FnMut(usize, [u32; 3]) -> u8) -> Vec<Draw> {
    let draws = draws.into_iter();
    let (min, max) = draws.size_hint();
    let mut out = Vec::with_capacity(max.unwrap_or(min));
    split_into(draws, directions, |d| out.push(d));
    out
}

fn split_into(
    draws: impl IntoIterator<Item = Draw>,
    mut directions: impl FnMut(usize, [u32; 3]) -> u8,
    mut visit: impl FnMut(Draw),
) {
    for d in draws {
        let mut emit = |first, end, dirs| {
            let faces = d.drawn(dirs);
            if faces > 0 {
                visit(Draw { first, count: end - first, dirs, faces, ..d });
            }
        };
        let end = d.first + d.count;
        let mut entries = d.first..end;
        let Some(mut first) = entries.next() else { continue };
        let mut dirs = directions(first as usize, d.dims);
        for i in entries {
            let next = directions(i as usize, d.dims);
            if next != dirs {
                emit(first, i, dirs);
                first = i;
                dirs = next;
            }
        }
        emit(first, end, dirs);
    }
}

/// One draw recorded directly (its immediates set): each run of its faces, of which `part`
/// (FIGURE-WHY) names what to draw, as indexed quads (`quads`) in chunks of [`QUAD_CHUNK`]
/// faces or as six vertices a face.
fn draw_direct(pass: &mut wgpu::RenderPass<'_>, d: &Draw, quads: bool, part: impl Fn(u32) -> [Option<std::ops::Range<u32>>; 2]) {
    for run in d.runs() {
        for faces in part(run.end - run.start).into_iter().flatten() {
            let (start, end) = (run.start + faces.start, run.start + faces.end);
            if quads {
                let mut at = start;
                while at < end {
                    let n = (end - at).min(QUAD_CHUNK);
                    pass.draw_indexed(0..n * 6, (4 * at) as i32, d.first..d.first + d.count);
                    at += n;
                }
            } else {
                pass.draw(start * 6..end * 6, d.first..d.first + d.count);
            }
        }
    }
}

/// **PIC-FINE: one step of a layer's draws, in their order**: a run of unskinned draws as one
/// multi-draw over `count` indirect records from record `first` of the frame's argument buffer,
/// or draw `0` of the list recorded directly (a skinned level names its skin records in the
/// draw's immediates, which a multi-draw cannot vary).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Multi { first: u32, count: u32 },
    Direct(u32),
    /// FINE-BOOKS C3: a multi-draw over the dynamic list's own records ([`Dev::DynArgs`]), in a
    /// frame merged from a static and a dynamic list ([`FineLists::merge`]).
    Dyn { first: u32, count: u32 },
    /// HIDDEN-CULL: a skinned draw of layer A as a multi-draw over its own `count` records from
    /// `first` (of the dynamic list's records when `dynamic`), with its level's first face and
    /// first skin record in the immediates, as its direct draw has them: so the camera's cull can
    /// test its entries as it tests every other's ([`CameraPlan::skin_records`]).
    Skin { first: u32, count: u32, face: u32, skin: i32, dynamic: bool },
}

/// One indexed draw's indirect record (`wgpu::util::DrawIndexedIndirectArgs`).
type Args = [u32; 5];

/// PIC-FINE: the steps of `draws` that `keep` takes, in their order, their indirect records
/// pushed onto `args`. For unskinned draws, indices plus base vertex locate the faces (four
/// vertices per face), and first instance locates the entries. Consecutive draws can then share
/// one multi-draw. Long runs draw in chunks of [`QUAD_CHUNK`] faces as a direct draw does.
fn plan_steps(draws: &[Draw], keep: impl Fn(&Draw) -> bool, args: &mut Vec<Args>, steps: &mut Vec<Step>) {
    for (i, d) in draws.iter().enumerate().filter(|(_, d)| keep(d)) {
        plan_draw(d, i as u32, args, steps);
    }
}

/// HIDDEN-CULL: a skinned draw's records, as its direct draw makes its calls (each run in chunks
/// of [`QUAD_CHUNK`] faces, base vertex from the level's first face, which the immediates carry),
/// and its step.
fn plan_skin(d: &Draw, args: &mut Vec<Args>, steps: &mut Vec<Step>) {
    let start = args.len() as u32;
    for run in d.runs() {
        let mut at = run.start;
        while at < run.end {
            let n = (run.end - at).min(QUAD_CHUNK);
            args.push([n * 6, d.count, 0, 4 * at, d.first]);
            at += n;
        }
    }
    let count = args.len() as u32 - start;
    if count > 0 {
        steps.push(Step::Skin { first: start, count, face: d.first_face, skin: d.skin, dynamic: false });
    }
}

/// Returns true if the indirect records now carry the whole draw.
fn plan_draw(d: &Draw, i: u32, args: &mut Vec<Args>, steps: &mut Vec<Step>) -> bool {
    if d.skin >= 0 || u64::from(d.first_face) + u64::from(d.spans[6]) > (i32::MAX / 4) as u64 {
        steps.push(Step::Direct(i));
        return false;
    }
    let start = args.len() as u32;
    let mut runs = d.runs().peekable();
    while let Some(run) = runs.next() {
        // Pair only a single instance. Across several, combining runs would draw
        // the second run of instance one before the first run of instance two.
        let len = run.end - run.start;
        if d.count == 1 && len <= PAIR_RUN
            && let Some(next) = runs.next_if(|r| r.start - run.end <= PAIR_GAP && r.end - r.start <= PAIR_RUN)
        {
            // Start len quads before the matching jump in quad_indices. Only the
            // vertex numbers include the skipped faces of the preceding gaps.
            let gap = next.start - run.end;
            let first = QUAD_CHUNK + (gap - 1) * PAIR_RUN - len;
            let face = first + gap * (gap - 1) / 2;
            let base = 4 * ((d.first_face + run.start) as i32 - face as i32);
            args.push([(len + (next.end - next.start)) * 6, 1, first * 6, base as u32, d.first]);
            continue;
        }
        let mut at = run.start;
        while at < run.end {
            let n = (run.end - at).min(QUAD_CHUNK);
            args.push([n * 6, d.count, 0, 4 * (d.first_face + at), d.first]);
            at += n;
        }
    }
    let added = args.len() as u32 - start;
    match steps.last_mut() {
        _ if added == 0 => {}
        Some(Step::Multi { first, count }) if *first + *count == start => *count += added,
        _ => steps.push(Step::Multi { first: start, count: added }),
    }
    true
}

/// **CULL-SIZE: draws with the oracle's entries left out** ([`census::Oracle`]): each draw
/// cut into the runs of its entries `skip` does not name; `None` passes them as they are.
struct SkipRows<'s, I> {
    draws: I,
    skip: Option<&'s [bool]>,
    /// The draw being cut, and its next entry.
    at: Option<(Draw, u32)>,
}

impl<'s, I: Iterator<Item = Draw>> SkipRows<'s, I> {
    fn new(draws: I, skip: Option<&'s [bool]>) -> Self {
        SkipRows { draws, skip, at: None }
    }
}

impl<I: Iterator<Item = Draw>> Iterator for SkipRows<'_, I> {
    type Item = Draw;

    fn next(&mut self) -> Option<Draw> {
        let Some(skip) = self.skip else { return self.draws.next() };
        let hidden = |i: u32| skip.get(i as usize).copied().unwrap_or(false);
        loop {
            let (d, mut i) = match self.at.take() {
                Some(at) => at,
                None => {
                    let d = self.draws.next()?;
                    (d, d.first)
                }
            };
            let end = d.first + d.count;
            while i < end && hidden(i) {
                i += 1;
            }
            if i >= end {
                continue;
            }
            let first = i;
            while i < end && !hidden(i) {
                i += 1;
            }
            if i < end {
                self.at = Some((d, i));
            }
            return Some(Draw { first, count: i - first, ..d });
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        if self.skip.is_none() { self.draws.size_hint() } else { (0, None) }
    }
}

/// Direction runs arrive in camera order. Keep the draw itself only when a
/// direct call will need it. The plant prefix and layer A can share a stream.
/// Layer B is interleaved with A, so collect its records separately to avoid
/// breaking up either layer's multi-draw.
struct CameraPlan {
    layers: [bool; 3],
    direct: Vec<Draw>,
    steps: Option<[Vec<Step>; 3]>,
    b_args: Vec<Args>,
    keep_all: bool,
    /// HIDDEN-CULL: layer A's skinned draws as records too ([`Step::Skin`]), so the card's cull
    /// reaches the animals ([`crate::wgpu_backend::life_feed::entry_cull_on`]).
    skin: bool,
    draws: u32,
    faces: u64,
    whole: u64,
}

impl CameraPlan {
    fn new(indirect: bool, keep_all: bool) -> Self {
        Self {
            layers: [false; 3], direct: Vec::new(), steps: indirect.then(Default::default),
            b_args: Vec::new(), keep_all, skin: false, draws: 0, faces: 0, whole: 0,
        }
    }

    /// HIDDEN-CULL: layer A's skinned draws as records (`on`) or direct draws.
    fn skin_records(mut self, on: bool) -> Self {
        self.skin = on;
        self
    }

    fn push(&mut self, d: Draw, args: &mut Vec<Args>) {
        let layer = if d.plant { 2 } else { usize::from(d.b) };
        self.layers[layer] = true;
        if let Some(steps) = &mut self.steps {
            let dest = if layer == 1 { &mut self.b_args } else { args };
            if self.skin && layer == 0 && d.skin >= 0 {
                plan_skin(&d, dest, &mut steps[layer]);
                if !self.keep_all {
                    return;
                }
            } else if plan_draw(&d, self.direct.len() as u32, dest, &mut steps[layer]) && !self.keep_all {
                return;
            }
        }
        self.direct.push(d);
    }

    fn record(&mut self, groups: impl Iterator<Item = Draw>, directions: Option<&impl Fn(usize, [u32; 3]) -> u8>,
        args: &mut Vec<Args>, mut visible: impl FnMut(&Draw)) {
        let mut whole = 0;
        let groups = groups.inspect(|d| whole += u64::from(d.faces) * u64::from(d.count));
        let emit = |d: Draw| {
            self.draws += 1;
            self.faces += u64::from(d.faces) * u64::from(d.count);
            visible(&d);
            self.push(d, args);
        };
        if let Some(dirs) = directions {
            split_into(groups, dirs, emit);
        } else {
            groups.for_each(emit);
        }
        self.whole += whole;
    }

    /// The plant prefix and the other layers share no runs or steps. Keep the
    /// camera's entry numbers throughout, then shift only the helper's command
    /// addresses past the plants. The plant depth cull needs that exact prefix.
    fn camera(mut self, order: &[(u64, u32)], plants: usize, models: &[ModelGpu],
        directions: Option<impl Fn(usize, [u32; 3]) -> u8 + Sync>, args: &mut Vec<Args>,
        scratch: &mut Vec<Args>, helper: Option<&rayon::ThreadPool>,
        trees: impl FnOnce(&mut Self, &mut Vec<Args>), skip: Option<&[bool]>) -> (Self, [u32; 4]) {
        // CULL-SIZE: the oracle's rows left out (`skip`, by entry; none for every other list).
        let others = SkipRows::new(camera_draws(&order[plants..], models, 0, |_| false)
            .map(|d| Draw { first: d.first + plants as u32, ..d }), skip);
        let dirs = directions.as_ref();
        let Some(pool) = helper.filter(|_| self.steps.is_some() && !self.keep_all) else {
            trees(&mut self, args);
            self.record(others, dirs, args, |_| {});
            return (self.finish(args), [0; 4]);
        };
        let mut tail = Self::new(true, false).skin_records(self.skin);
        scratch.clear();
        let launch = Instant::now();
        let mut ab = [launch; 2];
        let (tree_start, tree_end) = pool.in_place_scope(|scope| {
            scope.spawn(|_| {
                let start = Instant::now();
                tail.record(others, dirs, scratch, |_| {});
                ab = [start, Instant::now()];
            });
            let start = Instant::now();
            trees(&mut self, args);
            (start, Instant::now())
        });
        let wait = tree_end.elapsed();
        let tail = tail.finish(scratch);
        let [mut a, mut b, _] = tail.steps.expect("indirect layers");
        for step in a.iter_mut().chain(&mut b) {
            match step {
                Step::Multi { first, .. } | Step::Skin { first, .. } => *first += args.len() as u32,
                Step::Direct(i) => *i += self.direct.len() as u32,
                Step::Dyn { .. } => unreachable!("a plan's steps are its own list's"),
            }
        }
        let steps = self.steps.as_mut().expect("indirect plants");
        steps[0] = a;
        steps[1] = b;
        self.layers[..2].copy_from_slice(&tail.layers[..2]);
        self.direct.extend(tail.direct);
        args.append(scratch);
        self.draws += tail.draws;
        self.faces += tail.faces;
        self.whole += tail.whole;
        let times = [ab[0] - launch, ab[1] - ab[0], tree_end - tree_start, wait];
        (self, times.map(|d| d.as_micros() as u32))
    }

    fn finish(mut self, args: &mut Vec<Args>) -> Self {
        if !self.b_args.is_empty() {
            for step in &mut self.steps.as_mut().expect("indirect layer B")[1] {
                if let Step::Multi { first, .. } | Step::Skin { first, .. } = step {
                    *first += args.len() as u32;
                }
            }
            args.append(&mut self.b_args);
        }
        self
    }
}

/// **PIC-FINE: the layered meadow instances (the cover bricks) by tile of the ground**, each
/// tile's box holding its instances' cull boxes (their model's sphere, [`CULL_MARGIN`] past it):
/// a frame tests each tile once a lap, and an instance whose tile is out of view on every lap,
/// and whose model stands as its own (no switch fading), is out of view as its own test would
/// find it (a box inside one outside a plane is outside it too), so it is passed over at once.
/// Made again when the instances or a model change.
/// FINE-MOVE: each cover brick's row ([`cover::CoverRow`]) is kept here with its tile, made
/// again only for an instance whose place or model changed ([`MeadowGrid::refresh`]).
#[derive(Clone, Debug, Default)]
struct MeadowGrid {
    /// Rows begin with the first layered patch. The presenter changes the
    /// number of plants before it nearly every picture. Keep the same row
    /// numbers (and GPU addresses) across those shifts.
    first: usize,
    /// Each instance's tile ([`MeadowGrid::NONE`]: not a layered meadow instance in the
    /// ring's first lap, tested on its own).
    of: Vec<u32>,
    boxes: Vec<([f32; 3], [f32; 3])>,
    /// FINE-MOVE: each instance's row (a cover brick's: where `of` names a tile).
    rows: Vec<cover::CoverRow>,
    /// Patches made this frame, in order. The GPU patch table follows these same edits.
    updated: Vec<usize>,
    /// Extents of the base lap. Only patches inside it can use unadjusted lap shifts.
    period: (f32, f32),
    /// FINE-MOVE: the tiles by column and row (a remade row keeps its tile's number), and the
    /// columns a tile spans.
    ids: FxHashMap<(i32, i32), u32>,
    tile: f32,
    /// FINE-MOVE: rows made since the grid was (tests and diagnostics).
    made: u64,
}

/// FINE-MOVE: what changed since the grid was last brought up to date: everything, or these
/// models (put in place) and these instances (by index; the list's length the same).
#[derive(Clone, Debug, Default)]
struct GridDirty {
    all: bool,
    models: Vec<usize>,
    instances: Vec<usize>,
}

impl MeadowGrid {
    const NONE: u32 = u32::MAX;

    fn start(instances: &[FineInstance]) -> usize {
        instances.iter().position(|i| matches!(i.place, FinePlace::Meadow { layered: true, .. })).unwrap_or(instances.len())
    }

    fn tile_of(&self, index: usize) -> Option<u32> {
        self.of.get(index.checked_sub(self.first)?).copied().filter(|&t| t != Self::NONE)
    }

    /// Columns a tile spans each way.
    const TILE: f32 = 64.0;

    /// FINE-MOVE: **brought up to date with `instances` and `models`**: made whole when
    /// `dirty` says everything changed (or the list's length or the tile did); else only the
    /// rows of the instances it names and of those standing on the models it names are made
    /// again, and the tiles' boxes gathered afresh from the rows (a box is the same whichever
    /// order its rows come in). `dirty` is emptied.
    fn refresh(&mut self, instances: &[FineInstance], models: &[Model], (w, d): (f32, f32), tile: f32, dirty: &mut GridDirty) {
        self.updated.clear();
        let instances = &instances[self.first..];
        let whole = dirty.all || self.of.len() != instances.len() || self.tile != tile || self.period != (w, d);
        if !whole && dirty.models.is_empty() && dirty.instances.is_empty() {
            return;
        }
        let row = |ids: &mut FxHashMap<(i32, i32), u32>, inst: &FineInstance| match (inst.place, models.get(inst.model)) {
            (FinePlace::Meadow { pos, layered: true, .. }, Some(m)) if (0.0..w).contains(&pos[0]) && (0.0..d).contains(&pos[2]) => {
                let key = ((pos[0] / tile).floor() as i32, (pos[2] / tile).floor() as i32);
                let n = ids.len() as u32;
                (*ids.entry(key).or_insert(n), cover::CoverRow::new(pos, m))
            }
            _ => (Self::NONE, cover::CoverRow::default()),
        };
        if whole {
            self.ids.clear();
            self.of.clear();
            self.rows.clear();
            self.tile = tile;
            self.period = (w, d);
            for inst in instances {
                let (at, r) = row(&mut self.ids, inst);
                self.of.push(at);
                self.rows.push(r);
            }
            self.made += instances.len() as u64;
            dirty.instances.clear();
        } else {
            let mut redo = std::mem::take(&mut dirty.instances);
            if !dirty.models.is_empty() {
                dirty.models.sort_unstable();
                redo.extend(instances.iter().enumerate().filter(|(_, i)| dirty.models.binary_search(&i.model).is_ok()).map(|(n, _)| n));
            }
            if redo.is_empty() {
                dirty.instances = redo;
                dirty.models.clear();
                return;
            }
            redo.sort_unstable();
            redo.dedup();
            for &n in redo.iter().filter(|&&n| n < instances.len()) {
                let (at, r) = row(&mut self.ids, &instances[n]);
                self.of[n] = at;
                self.rows[n] = r;
                self.made += 1;
            }
            self.updated.extend(redo.iter().copied().filter(|&i| self.of.get(i).is_some_and(|&t| t != Self::NONE)));
            redo.clear();
            dirty.instances = redo;
        }
        dirty.all = false;
        dirty.models.clear();
        // Each tile's box holds its instances' cull boxes, a hair wider than the instance's
        // own, so rounding never passes over one its own test would keep.
        self.boxes.clear();
        self.boxes.resize(self.ids.len(), ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
        for (i, (inst, &at)) in instances.iter().zip(&self.of).enumerate() {
            if at == Self::NONE {
                continue;
            }
            if whole {
                self.updated.push(i);
            }
            let (FinePlace::Meadow { pos, .. }, Some(m)) = (inst.place, models.get(inst.model)) else { continue };
            let c = [0, 1, 2].map(|k| pos[k] + m.centre[k]);
            let r = m.radius + CULL_MARGIN + 0.01;
            let b = &mut self.boxes[at as usize];
            for k in 0..3 {
                b.0[k] = b.0[k].min(c[k] - r);
                b.1[k] = b.1[k].max(c[k] + r);
            }
        }
    }

    /// The laps each tile is in view on, a bit a lap (`shifts`: the laps' x and z; a lap past
    /// the 64th always set), drawn under the view's HORIZON bend (as the instances' own test,
    /// `ViewPlanes::in_view`). FINE-PREP: an instance of the tile is tested on those laps alone (a box
    /// inside one out of view is out of view too).
    fn seen(&self, planes: &GuardPlanes<'_>, shifts: &[(f32, f32)]) -> Vec<u64> {
        self.boxes.iter().map(|&(lo, hi)| shifts.iter().enumerate().fold(0u64, |m, (i, &(x, z))| {
            let seen = i >= 64 || planes.in_view([lo[0] + x, lo[1], lo[2] + z], [hi[0] + x, hi[1], hi[2] + z]);
            m | u64::from(seen) << i.min(63)
        })).collect()
    }
}

/// One frame of the pass, made by [`FinePass::prepare`] and drawn by `life.rs`.
pub(super) struct FineFrame {
    pipeline: wgpu::RenderPipeline,
    /// FINE-PLANTS-3: the grown plants' pipeline into the plant pass's layer, the arena the
    /// plant shade reads their samples from (FINE-PLANTS-6: entries, faces and palette rows,
    /// [`entry_slots`]), and the plants handing
    /// over between coarse and fine this frame (`rcore_plant.wgsl`'s `plantHand`: each plant's
    /// slot over a byte counting its fine Bayer samples, sorted; NEAREST-COPY: with its fine copy's anchor,
    /// x and z, the lap whose coarse cells take the share).
    plant_pipeline: wgpu::RenderPipeline,
    pub(super) arena: wgpu::Buffer,
    /// Logical camera instance to resident entry, also used by the camera depth test.
    copies: wgpu::Buffer,
    has_cover: bool,
    pub(super) handing: Vec<(u32, [f32; 2])>,
    group: wgpu::BindGroup,
    /// FINE-PREP: the lists shared with the pass's copy of its last frame ([`FineFrame::again`]).
    // Direct draws only, except when replaying all faces for a probe.
    draws: Arc<Vec<Draw>>,
    /// The quads' index buffer, when drawn indexed.
    quads: Option<wgpu::Buffer>,
    /// PIC-FINE: the frame's indirect records and each layer's steps (A, B; FINE-PLANTS-3 and the
    /// grown plants'), when drawn indexed on a device that takes an indirect first instance
    /// (`None`: every draw direct).
    indirect: Option<(wgpu::Buffer, [Vec<Step>; 3])>,
    /// FINE-BOOKS C3: the dynamic list's records ([`Step::Dyn`]), in a merged frame.
    dyn_args: Option<wgpu::Buffer>,
    /// The composite's rows after the frame's own, excluding grown plants.
    /// Each follows `figures::FigGpu` with anchor (-, -, layer B's weight, fade),
    /// tiles (-1, -1, the followed figure's frame index or -1, layered) and k (highlight, -, -, -).
    figs: Arc<Vec<[u32; 12]>>,
    /// FINE-BOOKS C3: a merged frame's static rows and the row they start at (past the
    /// dynamic list's reserved prefix, which `figs` holds).
    more_figs: Option<Arc<(u32, Vec<[u32; 12]>)>>,
    /// The frame's figures a fine instance stands in for (by frame index).
    hidden: Arc<[bool]>,
    /// Camera draws present on A, B and the plant layer. LIVE has its own batches.
    layers: [bool; 3],
    /// LAYER-B-RECT: the spheres (world centre on its lap, radius, voxels) of the instances
    /// drawn into layer B: the lap cull's own ([`CULL_MARGIN`] past the model's sphere).
    b_spheres: Arc<[([f32; 3], f32)]>,
    /// Posed bounds of layer A's SKIN faces and LIVE lattices.
    a_spheres: Arc<[([f32; 3], f32)]>,
    /// End of each per-instance, per-lap group. A skinned centre can interpolate
    /// between distant bones, so its mask spans the hull of the whole group.
    a_sphere_ends: Arc<[usize]>,
    /// The core's plant cells without those of the plants drawn fine on every copy (none when
    /// no plant is).
    pub(super) plant_cells: Option<(wgpu::Buffer, u32)>,
    /// NEAREST-COPY: of the cells the core's plant pass draws (`plant_cells`, or its own list),
    /// those each lap (x, z) leaves out: the plants drawn fine on that lap's copy.
    pub(super) plant_cuts: Vec<((i32, i32), Vec<std::ops::Range<u32>>)>,
    /// RF-SWITCH 4a: the plant indices a fine instance stands in for, ascending (under
    /// FEED_LIFE their slots: the plant pass's cull draws none of their cells), NEAREST-COPY:
    /// each on the lap of its fine copy alone, or on every lap.
    pub(super) hidden_plants: Vec<HiddenPlant>,
    pub(super) casting_plants: Vec<u32>,
    /// The LIVE instances' faces this frame, their figure records among `figs`.
    live: Option<super::fine_live::LiveFrame>,
    /// MODELS-SHADOW: the sun map's window and draws this frame (`None`: nothing casts).
    sun: Option<Arc<SunFrame>>,
    /// COVER-GUARD: **the layered cover's focal length for this picture's camera** (pixels a
    /// voxel spans times clip w, [`meadow_projection_of`]), handed to the draws with which the
    /// shader blends a cover brick's levels by the pixels a voxel spans at each blade's root.
    /// The entries carry their list camera's, which a guarded list's picture does not share:
    /// that value is a finite difference, the same for every camera of one projection only to
    /// a few millionths, and those move blades by a sample. Equal, bit for bit, to what the
    /// entries of the picture's own exact list carry.
    focal: f32,
    /// TRI-WHY: a counted picture's census on the device (`None` for every other picture).
    census: Option<Arc<census::CensusGpu>>,
    /// HIDDEN-CULL: the kept instances' numbers, as the card's cull lists them, and the camera
    /// instances the camera's records name (every record's run ends within them); COVER-CULL: the
    /// kept instances' copy references, what the camera's culled records read (the data group's
    /// binding 8).
    remap: wgpu::Buffer,
    refs: wgpu::Buffer,
    cull_rows: u32,
}

/// MODELS-SHADOW: one frame of the fine sun map ([`super::fine_sun`]).
struct SunFrame {
    pipeline: wgpu::RenderPipeline,
    window: super::fine_sun::SunWindow,
    draws: Vec<Draw>,
    /// PIC-FINE: the draws as steps over the frame's indirect records (`None`: direct).
    steps: Option<Vec<Step>>,
    /// The faces drawn (FINE-DIRS: those facing the sun).
    faces: u64,
}

/// **FINE-PREP: what a frame is made from**, beside the clock and the books: frames made from
/// equal keys are the same frame while nothing fades ([`FinePass::prepare`]). The views are
/// equal within a millionth ([`same_view`]).
#[derive(Clone)]
struct PrepKey {
    view: CoreView,
    size: (u32, u32),
    lod_size: (u32, u32),
    world: (u32, u32, u32, bool),
    /// The setters' changes ([`FinePass::inputs`]).
    inputs: u64,
    /// The renderer's figures and the animals it left out, when an instance follows a figure.
    figures: Option<(u64, u64)>,
    /// The traced sun, when a model can cast.
    sun: Option<[f32; 3]>,
    /// The cached map's active projection and receiver axes determine which copies cast.
    map: Option<life::raster_sun::Frame>,
    /// The plant tips the frame binds.
    tips: wgpu::Buffer,
    /// Prefix covered and maximum travel, even when the buffer hasn't moved.
    sway_bound: Option<(u32, f32)>,
    /// Whether the frame marks screen tiles; the pass's switches (shadows, shadow plants,
    /// indexed, indirect, debug levels, tiles, tile, appear time, style, LIVE handed).
    marks: bool,
    switches: ([bool; 7], [u32; 3], FineStyle, bool),
}

impl PartialEq for PrepKey {
    fn eq(&self, o: &PrepKey) -> bool {
        same_view(&self.view, &o.view)
            && (self.size, self.lod_size, self.world, self.inputs, self.figures, self.sun, self.marks, self.switches)
                == (o.size, o.lod_size, o.world, o.inputs, o.figures, o.sun, o.marks, o.switches)
            && self.tips == o.tips && self.sway_bound == o.sway_bound && self.map == o.map
    }
}

/// **FINE-PREP: whether two views draw the same frame**: equal but for a millionth of each
/// number (relative, or absolute below one). The game's still camera is made afresh each
/// picture from its focus, and its numbers move in their last bits (a focus depth of
/// 138.55235 one picture and 138.55237 the next); a millionth moves a point on a 2560-pixel
/// picture by under a hundredth of a pixel. Kept frames are compared with the view they were
/// made for, so a slow drift makes a frame afresh once it adds up.
fn same_view(a: &CoreView, b: &CoreView) -> bool {
    fn floats(v: &CoreView) -> impl Iterator<Item = f32> + '_ {
        let r = &v.rays;
        [r.origin, r.origin_x, r.origin_y, r.dir, r.dir_x, r.dir_y, v.eye, v.forward].into_iter().flatten()
            .chain(v.view_proj.into_iter().flatten())
            .chain([r.reach, v.haze_full, v.camera_focus_depth.unwrap_or(0.0), v.bend.at[0], v.bend.at[1], v.bend.k, v.bend.flat])
    }
    let near = |x: f32, y: f32| x == y || (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0);
    a.slice == b.slice && a.camera_focus_depth.is_some() == b.camera_focus_depth.is_some() && floats(a).zip(floats(b)).all(|(x, y)| near(x, y))
}

impl FineFrame {
    /// FINE-PREP: this frame again (its lists shared), for a frame made from the same; never a
    /// LIVE frame (whose jobs go up each frame).
    fn again(&self) -> FineFrame {
        FineFrame {
            pipeline: self.pipeline.clone(),
            plant_pipeline: self.plant_pipeline.clone(),
            arena: self.arena.clone(),
            copies: self.copies.clone(),
            has_cover: self.has_cover,
            handing: self.handing.clone(),
            group: self.group.clone(),
            draws: self.draws.clone(),
            quads: self.quads.clone(),
            indirect: self.indirect.clone(),
            dyn_args: self.dyn_args.clone(),
            figs: self.figs.clone(),
            more_figs: self.more_figs.clone(),
            hidden: self.hidden.clone(),
            layers: self.layers,
            b_spheres: self.b_spheres.clone(),
            a_spheres: self.a_spheres.clone(),
            a_sphere_ends: self.a_sphere_ends.clone(),
            plant_cells: self.plant_cells.clone(),
            plant_cuts: self.plant_cuts.clone(),
            hidden_plants: self.hidden_plants.clone(),
            casting_plants: self.casting_plants.clone(),
            live: None,
            sun: self.sun.clone(),
            focal: self.focal,
            census: None,
            remap: self.remap.clone(),
            refs: self.refs.clone(),
            cull_rows: self.cull_rows,
        }
    }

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
        self.layers.contains(&true) || self.live.as_ref().is_some_and(|l| l.any)
    }
    /// Whether any instance draws into layer B (a change of level fading).
    pub(super) fn has_b(&self) -> bool {
        self.layers[1] || self.live.as_ref().is_some_and(|l| l.has_b)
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
            draw_direct(pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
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
                        Step::Dyn { first, count } => {
                            let push = FinePush { k: [0, 0, -1, 1], origin: [0; 4] };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            pass.multi_draw_indexed_indirect(self.dyn_args.as_ref().expect("a merged frame's records"), u64::from(first) * 20, count);
                        }
                        Step::Skin { .. } => unreachable!("the sun's skinned draws are direct"),
                        Step::Direct(i) => direct(pass, &sun.draws[i as usize]),
                    }
                }
            }
            _ => sun.draws.iter().for_each(|d| direct(pass, d)),
        }
    }

    /// CameraPlan puts plants first, followed by A, B and sun. Count the
    /// contiguous prefixes only. Direct steps consume no indirect records.
    /// Keep the plant cull even when adding A would exceed one dispatch.
    pub(super) fn cull_prefix(&self, cover: bool) -> Option<[u32; 2]> {
        let (_, steps) = self.indirect.as_ref()?;
        let end = |layer: usize, start: u32| {
            steps[layer].iter().try_fold(start, |at, step| match *step {
                // FINE-BOOKS C3: the dynamic list's records are in a buffer of their own.
                Step::Direct(_) | Step::Dyn { .. } | Step::Skin { dynamic: true, .. } => Some(at),
                Step::Multi { first, count } | Step::Skin { first, count, dynamic: false, .. } if first == at => {
                    at.checked_add(count).filter(|&n| n <= 65535)
                }
                _ => None,
            })
        };
        let plants = end(2, 0)?;
        let records = if cover && self.has_cover { end(0, plants).unwrap_or(plants) } else { plants };
        (records != 0).then_some([plants, records])
    }

    /// **HIDDEN-CULL: what the card's cull of every entry runs over** ([`LifeCull::record_entries`]):
    /// the grown plants' records and, with `a`, layer A's after them, each a contiguous prefix of
    /// the frame's records (as [`Self::cull_prefix`] finds them, any number of instances a record),
    /// and a merged frame's dynamic layer-A records (from that list's first); `cover`: the cover's
    /// wind is known; `cover_terrain` (COVER-CULL): the terrain's tiles may skip a cover brick.
    /// `None`: nothing to cull.
    ///
    /// [`LifeCull::record_entries`]: crate::wgpu_backend::life_feed::LifeCull::record_entries
    pub(super) fn entry_inputs(&self, a: bool, cover: bool, cover_terrain: bool) -> Option<crate::wgpu_backend::life_feed::EntryInputs<'_>> {
        let (args, steps) = self.indirect.as_ref()?;
        // Contiguous runs of `dynamic`'s records from `start`; the other list's steps pass over.
        let end = |layer: usize, start: u32, dynamic: bool| {
            steps[layer].iter().try_fold(start, |at, step| {
                let (first, count) = match *step {
                    Step::Direct(_) => return Some(at),
                    Step::Multi { first, count } => if dynamic { return Some(at) } else { (first, count) },
                    Step::Dyn { first, count } => if dynamic { (first, count) } else { return Some(at) },
                    Step::Skin { first, count, dynamic: d, .. } => if d == dynamic { (first, count) } else { return Some(at) },
                };
                (first == at).then(|| at.checked_add(count)).flatten()
            })
        };
        let plants = end(2, 0, false)?;
        let records = if a { end(0, plants, false).unwrap_or(plants) } else { plants };
        let dyn_records = match &self.dyn_args {
            Some(d) if a => end(0, 0, true).filter(|&n| n > 0).map(|n| (d, n)),
            _ => None,
        };
        (records > 0 || dyn_records.is_some()).then_some(crate::wgpu_backend::life_feed::EntryInputs {
            args, records, plants, dyn_args: dyn_records, rows: self.cull_rows, arena: &self.arena, copies: &self.copies,
            remap: &self.remap, refs: &self.refs, cover, cover_terrain,
        })
    }

    /// HIDDEN-CULL: the list the camera's culled records read their instances through.
    #[cfg(test)]
    pub(super) fn remap(&self) -> &wgpu::Buffer {
        &self.remap
    }

    pub(super) fn cull_sources(&self) -> Option<[&wgpu::Buffer; 3]> {
        Some([&self.indirect.as_ref()?.0, &self.arena, &self.copies])
    }

    /// Whether a plant visibility pass has any grown plants to draw.
    pub(super) fn has_plant_draws(&self) -> bool {
        self.layers[2]
    }

    /// **FINE-PLANTS-3: the grown plants into an open plant visibility pass** (its layer and
    /// depth, over the core's camera group `cam`), from the cull's records (`visible`; HIDDEN-CULL:
    /// `remap`, records of the kept entries, read through the cull's list).
    pub(super) fn draw_plants(&self, pass: &mut wgpu::RenderPass<'_>, world: &wgpu::BindGroup, cam: &wgpu::BindGroup,
        visible: Option<&wgpu::Buffer>, remap: bool) {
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
            draw_direct(pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
        };
        match &self.indirect {
            Some((args, steps)) => {
                let through = i32::from(remap && visible.is_some());
                let args = visible.unwrap_or(args);
                for step in &steps[2] {
                    match *step {
                        Step::Multi { first, count } => {
                            let push = FinePush { k: [0, 0, -1, 1], origin: [0, 0, 0, through] };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            pass.multi_draw_indexed_indirect(args, u64::from(first) * 20, count);
                        }
                        Step::Skin { .. } => unreachable!("a grown plant is never skinned"),
                        Step::Dyn { first, count } => {
                            let push = FinePush { k: [0, 0, -1, 1], origin: [0; 4] };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            pass.multi_draw_indexed_indirect(self.dyn_args.as_ref().expect("a merged frame's records"), u64::from(first) * 20, count);
                        }
                        Step::Direct(i) => direct(pass, &self.draws[i as usize]),
                    }
                }
            }
            None => self.draws.iter().filter(|d| d.plant).for_each(|d| direct(pass, d)),
        }
    }

    #[cfg(feature = "rtx")]
    pub(super) fn use_receiver_pipelines(&mut self, fine: &wgpu::RenderPipeline, live: &wgpu::RenderPipeline) {
        self.pipeline = fine.clone();
        if let Some(f) = &mut self.live { f.pipeline = live.clone(); }
    }

    /// Whether frame figure `index` is drawn by a fine instance instead.
    pub(super) fn hides(&self, index: usize) -> bool {
        self.hidden.get(index).copied().unwrap_or(false)
    }
    /// The figure records' bytes, written after the frame's `before` records, each run with
    /// its byte offset from there (FINE-BOOKS C3: a merged frame's static rows start past the
    /// dynamic list's reserved prefix; the rows between are never named).
    pub(super) fn fig_parts(&self) -> impl Iterator<Item = (u64, &[u8])> + '_ {
        let more = self.more_figs.as_deref().map(|(at, rows)| (u64::from(*at) * 48, bytemuck::cast_slice(rows.as_slice())));
        std::iter::once((0, bytemuck::cast_slice(self.figs.as_slice()))).chain(more).filter(|(_, b)| !b.is_empty())
    }
    /// SENSOR: each figure row's index from the frame's `before` records (a camera fragment's
    /// figure number less `before` and one, `rcore_fine.wgsl`'s `vInfo.w`) and the frame
    /// figure it follows (`u32::MAX`: none).
    pub(super) fn fig_frame_indices(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let more = self.more_figs.as_deref().map(|(at, rows)| (*at, rows.as_slice()));
        std::iter::once((0, self.figs.as_slice())).chain(more)
            .flat_map(|(at, rows)| rows.iter().enumerate().map(move |(k, row)| (at + k as u32, row[6])))
    }
    /// A camera draw's [`FinePush::origin`]: the layer's origin, and this picture's layered focal.
    fn push_origin(&self, origin: (u32, u32)) -> [i32; 4] {
        [origin.0 as i32, origin.1 as i32, self.focal.to_bits() as i32, 0]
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
        visible_a: Option<&wgpu::Buffer>,
        visible_dyn: Option<&wgpu::Buffer>,
        remap: bool,
    ) {
        if let Some(live) = &self.live {
            live.draw(pass, b, world, cam, images, before, origin);
        }
        if !self.layers[usize::from(b)] {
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
            // Layer A's records as the cull kept them (each list's, where it ran), HIDDEN-CULL:
            // those of the entry cull read through its list.
            let (main, dynamic) = if b { (None, None) } else { (visible_a, visible_dyn) };
            let dyn_args = self.dyn_args.as_ref();
            let records = |dynamic_list: bool| {
                let (culled, own) = if dynamic_list { (dynamic, dyn_args) } else { (main, Some(args)) };
                let own = own.expect("a merged frame's records");
                (culled.unwrap_or(own), i32::from(remap && culled.is_some()))
            };
            for step in &steps[usize::from(b)] {
                let d = match *step {
                    Step::Multi { first, count } | Step::Dyn { first, count } => {
                        let (records, through) = records(matches!(step, Step::Dyn { .. }));
                        let mut push = FinePush { k: [0, before as i32, -1, 1], origin: self.push_origin(origin) };
                        push.origin[3] = through;
                        pass.set_immediates(0, bytemuck::bytes_of(&push));
                        pass.multi_draw_indexed_indirect(records, u64::from(first) * 20, count);
                        continue;
                    }
                    Step::Skin { first, count, face, skin, dynamic } => {
                        let (records, through) = records(dynamic);
                        let mut push = FinePush { k: [face as i32, before as i32, skin, 1], origin: self.push_origin(origin) };
                        push.origin[3] = through;
                        pass.set_immediates(0, bytemuck::bytes_of(&push));
                        pass.multi_draw_indexed_indirect(records, u64::from(first) * 20, count);
                        continue;
                    }
                    Step::Direct(i) => &self.draws[i as usize],
                };
                let push = FinePush {
                    k: [d.first_face as i32, before as i32, d.skin, 1],
                    origin: self.push_origin(origin),
                };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                draw_direct(pass, d, true, |n| [Some(0..n), None]);
            }
            return;
        }
        for d in self.draws.iter().filter(|d| d.b == b && !d.plant) {
            let push = FinePush {
                k: [d.first_face as i32, before as i32, d.skin, i32::from(self.quads.is_some())],
                origin: self.push_origin(origin),
            };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            // FIGURE-WHY: the part a probe names of each run of the directions it shows.
            draw_direct(pass, d, self.quads.is_some(), |n| why.fine_faces(n));
        }
    }
}

/// The camera walk needs these together, even across model and draw-order changes.
#[derive(Default)]
struct InstanceHistory {
    level: Option<LodState>,
    swap: Option<ModelSwap>,
    /// The copy held by a grown plant survives a reset of the level and model.
    plant_lap: Option<(i32, i32)>,
}

impl InstanceHistory {
    fn step_level(&mut self, ideal: f32, levels: u8, now: f64, look: &LodLook) -> LodState {
        let state = self.level.get_or_insert_with(|| LodState::new(ideal, levels));
        state.update(ideal, levels, now, look);
        *state
    }

    fn forget_model_and_level(&mut self) {
        self.level = None;
        self.swap = None;
    }
}

/// One history per key. The camera and cover walks only need the row number
/// for a scene index. Resolve those numbers when the list of keys changes.
#[derive(Default)]
struct Histories {
    rows: Vec<InstanceHistory>,
    order: Vec<usize>,
    by_key: FxHashMap<u64, usize>,
    slots: Vec<HistorySlot>,
    #[cfg(test)]
    probes: usize,
}

struct HistorySlot {
    key: u64,
    occupied: bool,
    seen: bool,
}

impl Histories {
    fn at(&self, index: usize) -> &InstanceHistory {
        &self.rows[self.order[index]]
    }

    fn at_mut(&mut self, index: usize) -> &mut InstanceHistory {
        &mut self.rows[self.order[index]]
    }

    fn refresh(&mut self, instances: &[FineInstance], mut dropped: impl FnMut(u64)) {
        const NEW: usize = usize::MAX;
        self.order.resize(instances.len(), NEW);
        // A splice shifts a whole run. Try the next consecutive row, then
        // the instance's previous row. Only an exact key match can take it.
        let mut next = 0;
        let mut missing = false;
        for (at, inst) in self.order.iter_mut().zip(instances) {
            let fits = |i: usize| self.slots.get(i).is_some_and(|s| s.occupied && s.key == inst.key);
            if fits(next) {
                *at = next;
            } else if !fits(*at) {
                #[cfg(test)]
                { self.probes += 1; }
                *at = self.by_key.get(&inst.key).copied().unwrap_or(NEW);
            }
            if *at == NEW {
                missing = true;
            } else {
                self.slots[*at].seen = true;
                next = *at + 1;
            }
        }
        // Wait for all survivors before reusing a row. Repeated keys
        // (including new ones below) share one row in any draw order.
        for slot in &mut self.slots {
            if slot.occupied && !slot.seen {
                #[cfg(test)]
                { self.probes += 1; }
                self.by_key.remove(&slot.key);
                dropped(slot.key);
            }
            slot.occupied = std::mem::take(&mut slot.seen);
        }
        if !missing { return; }
        let mut free = 0;
        for (at, inst) in self.order.iter_mut().zip(instances) {
            if *at != NEW { continue; }
            #[cfg(test)]
            { self.probes += 1; }
            *at = *self.by_key.entry(inst.key).or_insert_with(|| {
                while free < self.slots.len() && self.slots[free].occupied { free += 1; }
                let slot = HistorySlot { key: inst.key, occupied: true, seen: false };
                if free == self.slots.len() {
                    self.slots.push(slot);
                    self.rows.push(InstanceHistory::default());
                } else {
                    self.slots[free] = slot;
                    self.rows[free] = InstanceHistory::default();
                }
                free
            });
        }
    }
}

/// **FINE-BOOKS: the fine pass's device side.** Every device handle of the pass, the switches
/// its setters set, and what the last picture made (its frame, stats and picks). The books
/// ([`FineBooks`]) hold every other thing a frame is made from; a frame is the books' lists
/// ([`FineBooks::build`]) finished here ([`Self::prepare`]).
pub(super) struct FinePass {
    pipeline: wgpu::RenderPipeline,
    /// FINE-PLANTS-3: the grown plants into the plant pass's layer.
    plant_pipeline: wgpu::RenderPipeline,
    /// MODELS-SHADOW: the sun map's pipeline ([`super::fine_sun`]).
    sun_pipeline: wgpu::RenderPipeline,
    data_layout: wgpu::BindGroupLayout,
    /// The buffers the books write into ([`FineSink`]).
    dev: FineDevice,
    still_tips: wgpu::Buffer,
    skin: wgpu::Buffer,
    /// PRESENTER-QUIET: "core fine data" with the eight buffers it binds, kept while they are
    /// the same ones. The arena (bound three times) and `skin` are replaced by
    /// [`Self::set_models`] and as the arena grows or shrinks; the tips are the caller's
    /// (RF-LIFE's slots, the plant pass's, or `still_tips`); `bones`, `still_tips` and
    /// `sun_uniform` are made once, keyed all the same.
    data_group: Option<([wgpu::Buffer; 9], wgpu::BindGroup)>,
    /// HIDDEN-CULL: the card's cull's list of the kept camera instances (a word each), and
    /// (COVER-CULL) their copy references (four words each), which the culled records' vertex
    /// reads ([`FineFrame::entry_inputs`]).
    remap: wgpu::Buffer,
    refs: wgpu::Buffer,
    quads: wgpu::Buffer,
    /// PIC-FINE: whether the device takes a first instance from indirect records (else every
    /// draw is direct).
    pub(super) indirect: bool,
    /// Whether fine plants cast into the sun map too (off: their cells in the volume cast,
    /// as before).
    shadow_plants: bool,
    /// Whether the fine models cast at all (a capture's A/B).
    shadows: bool,
    indexed: bool,
    debug_levels: bool,
    /// The frame clock the next frame's picks and fades run on ([`Self::set_clock`]).
    now: f64,
    pub(super) stats: FineStats,
    pub(super) cpu: FineCpu,
    /// RESOLVE-LEVELS: each in-view instance's pick on the last frame.
    pub(super) picks: Vec<FinePick>,
    /// FINE-RIG Arm LIVE, built the first frame a LIVE instance draws and kept while the pass
    /// lives; the style asked for.
    live: Option<super::fine_live::LivePass>,
    style: FineStyle,
    /// LIVE-WARM-2: whether the pass waits for its LIVE arm to be handed
    /// ([`Self::set_live_arm`]; `false`, the default until something hands or promises one:
    /// the first frame asking for LIVE builds it itself, as before).
    live_handed: bool,
    /// FINE-PREP: the last frame made, what it was made from and the screen tiles it asked
    /// for: a frame made from the same is that frame again ([`Self::prepare`]).
    last: Option<(PrepKey, FineFrame, Vec<super::layer_b::Need>)>,
    /// FINE-PREP: frames made and frames reused (tests and diagnostics).
    pub(super) frames: [u64; 2],
    /// FINE-MOVE: whether settled cover bricks take the cover walk (on; off walks each one
    /// by the general walk, a test's A/B).
    pub(super) cover_walk: bool,
    pub(super) tiles: bool,
    /// FINE-DIRS: whether each draw submits only the directions its entries can show (on;
    /// `CUBARIUM_FINE_DIRS=off` draws every face, for comparing pictures and timings).
    pub(super) dirs_cull: bool,
    /// Columns a tile spans ([`MeadowGrid::TILE`]; a test's smaller world, smaller).
    pub(super) tile: f32,
    appear_s: f32,
    /// FAR-LOOKS: output pixels per world voxel below which far cover bricks use coarser 1-voxel blocks (`0` off).
    pub(super) cover_far_px: f32,
    /// FINE-BOOKS: whether a frame's writes are recorded and installed whole
    /// (`CUBARIUM_FINE_BOOKS=record`, an A/B of the same pictures) or made as the books go
    /// (the default).
    pub(super) record: bool,
    pub(super) books: FineBooks,
    /// FINE-BOOKS C3: the dynamic books, when the frame is split (`CUBARIUM_FINE_BOOKS=split`,
    /// [`Self::set_split`]): `books` then hold the static instances and build the static list,
    /// recorded and installed whole as P3's lister's will be; these hold the animals and the
    /// drone and build the dynamic list each picture, written as they go; the two merged for
    /// the draw ([`FineLists::merge`]).
    pub(super) split: Option<Box<FineBooks>>,
    /// FINE-ASIDE: the static list made on the lister ([`aside`]); `None`: on this thread.
    aside: Option<Box<aside::Aside>>,
    /// TRI-WHY: whether the lists made carry a census ([`Self::set_census`]: a counted frame
    /// asked), what its pipelines are made from and the pipelines once made, and the last
    /// census picture's list with its camera, drawn size and device counts.
    census: bool,
    census_src: census::CensusSource,
    census_pipes: Option<Arc<census::CensusPipes>>,
    census_last: Option<CensusLast>,
    /// CULL-SIZE: whether the oracle is asked ([`census::oracle_asked`], or a test), the
    /// oracle the last census armed (set by [`Self::census`], read by [`Self::prepare`]), and
    /// what it did since.
    oracle_on: bool,
    oracle: std::sync::Mutex<Option<Arc<census::Oracle>>>,
    oracle_counts: census::OracleCounts,
}

/// TRI-WHY: a census picture's list, its centred camera and drawn size, and its device part.
struct CensusLast {
    list: census::CensusList,
    view: CoreView,
    size: (u32, u32),
    gpu: Option<Arc<census::CensusGpu>>,
}

/// **FINE-BOOKS: the device buffers the books write** ([`FineSink`]'s targets).
pub(super) struct FineDevice {
    /// FINE-PLANTS-6: the entries, faces and palette rows ([`entry_slots`]).
    arena: wgpu::Buffer,
    bones: wgpu::Buffer,
    /// MODELS-SHADOW: the sun map's frame uniform ([`super::fine_sun`]).
    sun_uniform: wgpu::Buffer,
    /// The frame's copy list and settled cover levels, bound at 7.
    cover: wgpu::Buffer,
    /// PIC-FINE: the indirect records of a frame's draws (grown as a frame asks).
    args: wgpu::Buffer,
    /// FINE-BOOKS C3: the dynamic list's records in a split frame (grown as it asks).
    dyn_args: wgpu::Buffer,
}

/// FINE-BOOKS: a buffer the books write ([`FineSink`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Dev {
    Arena,
    Cover,
    Bones,
    Sun,
    Args,
    DynArgs,
}

/// **FINE-BOOKS: where the books' device work goes.** [`WriteNow`] does it as the books go,
/// as the pass always did; [`Record`] keeps it, in order, for [`FinePass::install`]. The books
/// never hold a device handle: they keep their own mirror of each buffer's size.
pub(super) trait FineSink {
    /// `bytes` into `to` from `offset` (a queue write).
    fn write(&mut self, to: Dev, offset: u64, bytes: &[u8]);
    /// `to` made afresh, `size` bytes, its old contents dropped (the copies and the indirect
    /// records growing; `to` is never the arena).
    fn remake(&mut self, to: Dev, size: u64);
    /// The arena made `size` bytes, its old bytes copied to the same places on the device
    /// ([`grow_arena`]'s ordering).
    fn grow_arena(&mut self, size: u64);
    /// The arena made `size` bytes afresh, each `(from, to, bytes)` of the old one copied in
    /// ([`FineBooks::shrink`]).
    fn repack_arena(&mut self, size: u64, moves: &[(u64, u64, u64)]);
}

/// FINE-BOOKS: the sink that makes each write on the device at once (today's frame).
pub(super) struct WriteNow<'a> {
    pub(super) gpu: &'a Gpu,
    pub(super) dev: &'a mut FineDevice,
}

impl FineDevice {
    fn buffer(&self, to: Dev) -> &wgpu::Buffer {
        match to {
            Dev::Arena => &self.arena,
            Dev::Cover => &self.cover,
            Dev::Bones => &self.bones,
            Dev::Sun => &self.sun_uniform,
            Dev::Args => &self.args,
            Dev::DynArgs => &self.dyn_args,
        }
    }
}

impl FineSink for WriteNow<'_> {
    fn write(&mut self, to: Dev, offset: u64, bytes: &[u8]) {
        self.gpu.queue.write_buffer(self.dev.buffer(to), offset, bytes);
    }

    fn remake(&mut self, to: Dev, size: u64) {
        match to {
            Dev::Cover => self.dev.cover = storage(self.gpu, "core fine copies", size),
            Dev::Args => self.dev.args = indirect_args(self.gpu, size / std::mem::size_of::<Args>() as u64),
            Dev::DynArgs => self.dev.dyn_args = indirect_args(self.gpu, size / std::mem::size_of::<Args>() as u64),
            _ => unreachable!("only the copies and the records are made afresh"),
        }
    }

    fn grow_arena(&mut self, size: u64) {
        let grown = storage(self.gpu, "core fine arena", size);
        let mut encoder = self.gpu.encoder("core fine arena grows");
        encoder.copy_buffer_to_buffer(&self.dev.arena, 0, &grown, 0, self.dev.arena.size().min(grown.size()));
        self.gpu.queue.submit([encoder.finish()]);
        self.dev.arena = grown;
    }

    fn repack_arena(&mut self, size: u64, moves: &[(u64, u64, u64)]) {
        let fresh = storage(self.gpu, "core fine arena", size);
        let mut encoder = self.gpu.encoder("core fine arena shrink");
        for &(from, to, bytes) in moves {
            encoder.copy_buffer_to_buffer(&self.dev.arena, from, &fresh, to, bytes);
        }
        self.gpu.queue.submit([encoder.finish()]);
        self.dev.arena = fresh;
    }
}

/// **FINE-BOOKS: every non-device thing a fine frame is made from**: the scene, the models'
/// places in the arena and its slots, each key's level, style and history, the cover grid and
/// the rows the device holds (their mirror), with the room kept between frames. `Send`: no
/// device handle, no `Rc`, no borrow, so a list can be built on another thread
/// ([`Self::build`]).
pub(super) struct FineBooks {
    models: Vec<ModelGpu>,
    /// COVER-WIRE: the arena's slots, taken and free (PIC-FINE: a model put in place of one it
    /// outgrows gives the old ones back, [`Slots`]; FINE-PLANTS-6: the entries' always taken).
    slots: Slots,
    /// The arena's bytes on the device (its mirror), and the most the device's limits let it
    /// grow to, in slots.
    arena_size: u64,
    arena_most: u64,
    /// The indirect records' room on the device, in records.
    args_room: u64,
    /// The bytes the models take in the arena.
    model_bytes: u64,
    /// PIC-FINE: how often the arenas grew (diagnostics and tests).
    pub(super) arena_grows: u32,
    /// FINE-PLANTS-3: how often they shrank.
    pub(super) arena_shrinks: u32,
    scene: FineScene,
    /// The posed instances' skinning rows this frame ([`FinePlace::Posed`]).
    poses: Vec<[[f32; 4]; 3]>,
    /// RESOLVE-DEFAULT: the rows changed since [`FinePass::take_moved`] last asked.
    poses_moved: bool,
    history: Histories,
    /// Each instance's style over time (FINE-RIG Arm LIVE).
    styles: FxHashMap<u64, StyleFade>,
    /// MODELS-WORLD: when a building was first seen (it eases in from then).
    appeared: FxHashMap<u64, f64>,
    /// PIC-FINE: the scene's keys changed since the books last dropped the keys gone (a
    /// frame whose list holds the same keys has nothing to drop).
    keys_changed: bool,
    /// PIC-FINE: each instance's laps in view, kept between instances and frames.
    lap_buf: Vec<(usize, f32, f32)>,
    /// FINE-PREP: a frame's candidate entries, their order and the entries uploaded, kept
    /// between frames for their room (no frame grows them from empty).
    cands: Cands,
    near_buf: Vec<(f32, u32)>,
    /// Candidate copies and the result of admission, indexed once by plant slot.
    plant_copies: PlantCopies,
    /// PLANT-CAP-2, diagnostics: the last prepared frame's plant draws as (model, level, faces
    /// an entry, entries).
    plant_draws: Vec<(usize, u8, u32, u32)>,
    order_buf: Vec<(u64, u32)>,
    /// FINE-ROWS: the order's radix sort's room.
    sort_buf: Vec<(u64, u32)>,
    /// The arena's physical rows, with a dense prefix of resident plants.
    entry_buf: resident::EntryRows,
    /// The frame's copy list and settled cover levels (the books of [`FineDevice::cover`]).
    cover_data: resident::CoverData,
    /// PIC-FINE: the indirect records a frame writes and the helper's camera records for
    /// layers A and B, kept for their room.
    arg_buf: Vec<Args>,
    layer_args: Vec<Args>,
    /// The frame's picks while it is built, and the room of the last ones handed back.
    picks: Vec<FinePick>,
    spare_picks: Vec<FinePick>,
    /// FINE-PREP: counts every change the setters make to the models, instances, poses and
    /// books a frame is made from ([`PrepKey`]); whether the instances hold figures or plants
    /// (whose frames read the renderer's figures and plant cells).
    inputs: u64,
    has_figures: bool,
    has_plants: bool,
    /// Whether any instance can cast into the sun map (a meadow instance never does), whose
    /// frames read the sun.
    has_casters: bool,
    /// PIC-FINE: the cover bricks by tile.
    meadow_grid: MeadowGrid,
    /// FINE-MOVE: what changed since the grid was brought up to date.
    grid_dirty: GridDirty,
    /// FINE-MOVE: the cover walk's runs' lists, kept for their room.
    cover_chunks: Vec<cover::CoverChunk>,
    /// One flag per instance from the first patch, refreshed before overlapping the walks.
    cover_settled: Vec<bool>,
    /// The camera work before the meadow, in draw order. Only the serial
    /// walk changes a plant's history or emits a candidate.
    plant_projections: Vec<Option<PlantProjection>>,
    /// The presenter's helpers for both walks. None runs on the calling thread.
    helpers: Option<Arc<rayon::ThreadPool>>,
    /// The levels were forgotten: keys first seen on the next frame appear whole.
    forgot: bool,
    /// FINE-PLANTS: how a grown plant's voxels change ([`FinePass::set_plant_timing`]).
    plant_timing: PlantTiming,
    /// FINE-BOOKS C3: the share of the frame's address spaces its lists fill ([`Part`]).
    part: Part,
    /// FINE-BOOKS C3: each model's generation (new with each put, palette put, whole list
    /// and repack), and the next: a dynamic books' mirror copies the models whose generation
    /// moved ([`Self::mirror_models`]).
    model_gens: Vec<u64>,
    gen_next: u64,
}

const _: () = {
    const fn send<T: Send>() {}
    send::<FineBooks>();
};

/// FINE-BOOKS: the pass's switches a frame is made with (its setters' and the caller's).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Switches {
    pub(super) shadows: bool,
    pub(super) shadow_plants: bool,
    pub(super) indexed: bool,
    pub(super) indirect: bool,
    pub(super) debug_levels: bool,
    pub(super) tiles: bool,
    pub(super) dirs_cull: bool,
    pub(super) cover_walk: bool,
    pub(super) tile: f32,
    pub(super) appear_s: f32,
    pub(super) cover_far_px: f32,
    pub(super) style: FineStyle,
    pub(super) live_handed: bool,
}

/// FINE-BOOKS: the world's size a frame is made in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct World {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u32,
    pub(super) wrap_z: bool,
}

/// **FINE-BOOKS C3: the share of a frame's address spaces a build fills.** `Whole` is the
/// single build of every instance (the default). A split frame is two builds, merged for the
/// draw ([`FineLists::merge`]): the static books' (plants, cover bricks, buildings) and the
/// dynamic books' (animals and the drone, [`FinePlace::Figure`] and [`FinePlace::Posed`]),
/// each within regions of its own, so that neither list's addresses depend on the other's
/// counts. The dynamic list takes the first [`dyn_share`] figure rows, the last [`dyn_share`]
/// entry rows and copies (its camera copies and sun casts together, as the whole list's cap),
/// and its records in a buffer of its own ([`Dev::DynArgs`]); the static list the rest. Past
/// its share an animal competes by distance with the animals alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Whole,
    Static,
    Dynamic,
}

/// FINE-BOOKS C3: the dynamic list's reserved share of each cap ([`Part`]): a sixteenth,
/// 4,096 figure rows, entry rows and copies of the default 65,536.
pub(super) fn dyn_share() -> usize {
    (max_entries() / 16).max(1)
}

impl Part {
    /// The first figure row the part's `local`s name, and how many rows it may take.
    fn figs(self) -> (usize, usize) {
        let all = fine_figs();
        let share = dyn_share().min(all);
        match self {
            Part::Whole => (0, all),
            Part::Static => (share, all - share),
            Part::Dynamic => (0, share),
        }
    }

    /// The first entry row and copy the part fills, and how many it may take.
    fn rows(self) -> (usize, usize) {
        let all = max_entries();
        let share = dyn_share().min(all);
        match self {
            Part::Whole => (0, all),
            Part::Static => (0, all - share),
            Part::Dynamic => (all - share, share),
        }
    }
}

/// **FINE-BOOKS C3: a walked list** ([`FineBooks::walk`]): its camera draws planned, its sun
/// casts not yet laid out ([`FineBooks::lay`]).
pub(super) struct Walked {
    casts: Vec<((usize, u8), EntryGpu, [f32; 3], f32)>,
    casters: u32,
    cover_count: usize,
    draws: Vec<Draw>,
    steps: Option<[Vec<Step>; 3]>,
    layers: [bool; 3],
    bones: Vec<[[f32; 4]; 3]>,
    live_rows_only: u32,
    figs: Vec<[u32; 12]>,
    hidden: Vec<bool>,
    b_spheres: Vec<([f32; 3], f32)>,
    a_spheres: Vec<([f32; 3], f32)>,
    a_sphere_ends: Vec<usize>,
    handing: Vec<(u32, [f32; 2])>,
    needs: Vec<super::layer_b::Need>,
    live: Option<super::fine_live::LiveBatch>,
    lap_shifts: Vec<(f32, f32)>,
    new_swap: bool,
    stats: FineStats,
    cpu: FineCpu,
    stage_at: Instant,
    /// FINE-BOOKS C4: a cap cut its instances or entries.
    capped: bool,
    /// TRI-WHY: its drawn entries, when the job asked for a census.
    census: Option<Box<census::CensusList>>,
}

/// **FINE-BOOKS C3: the sun map's window a frame's casts are laid out in**: the rasterised
/// map's, else (the traced sun) one over the casters of every list the frame draws, so a
/// split frame's two lists cast into the one window the whole list's casters would make.
pub(super) fn sun_window(job: &Job<'_>, lists: &[&Walked]) -> Option<super::fine_sun::SunWindow> {
    match &job.raster {
        Some(r) => r.window,
        None => {
            let casters: Vec<([f32; 3], f32)> = lists.iter().flat_map(|l| l.casts.iter().map(|c| (c.2, c.3))).collect();
            super::fine_sun::SunWindow::over(&casters, job.sun, job.world.width, job.world.depth, job.world.wrap_z)
        }
    }
}

/// **FINE-BOOKS: what one picture lends a build**, read on the picture thread: the figures it
/// draws with their bones, the animals it left out, and LIVE's arm. A list built without them
/// ([`Picture::none`]) owns all it reads.
#[derive(Clone, Copy)]
pub(super) struct Picture<'a> {
    pub(super) figures: &'a crate::figures::FigureFrame,
    /// PIC-COST: where each animal left out of the figures stands, by id, ascending.
    pub(super) unposed: &'a [(u64, [f32; 3])],
    pub(super) live: Option<&'a super::fine_live::LivePass>,
}

impl Picture<'static> {
    /// FINE-BOOKS C3: nothing lent (a static list's job: no figure, no bone, no LIVE).
    pub(super) fn none() -> Self {
        static EMPTY: std::sync::LazyLock<crate::figures::FigureFrame> = std::sync::LazyLock::new(|| crate::figures::FigureFrame {
            figures: Vec::new(), palette: Vec::new(), whole_pixels: false, supersample: 1, bones: Vec::new(),
        });
        Picture { figures: &EMPTY, unposed: &[], live: None }
    }
}

impl Picture<'_> {
    fn unposed_figure(&self, id: u64) -> Option<[f32; 3]> {
        self.unposed.binary_search_by_key(&id, |u| u.0).ok().map(|i| self.unposed[i].1)
    }
}

/// **FINE-BOOKS: what a list is built for**: the camera, the pictures' sizes, the world, the
/// clock, the sun, the switches, and what the picture lends ([`Picture`]).
pub(super) struct Job<'a> {
    pub(super) view: CoreView,
    /// The target the frame is drawn into (its screen tiles) and the picture the levels are
    /// picked for ([`FinePass::prepare`]).
    pub(super) size: (u32, u32),
    pub(super) lod_size: (u32, u32),
    pub(super) world: World,
    pub(super) now: f64,
    /// The sun the casters cast along (the map's world sun, or the look's).
    pub(super) sun: [f32; 3],
    /// The sun map's frame, when the map is rasterised.
    pub(super) raster: Option<super::life::raster_sun::Frame>,
    /// Whether the frame marks screen tiles ([`FineLists::needs`]).
    pub(super) marks: bool,
    /// RF-LIFE: whether the plant pass draws the feed's tips (a plant is then its stand's
    /// slot), and the sway's bound for the facing tests.
    pub(super) life_tips: bool,
    pub(super) sway_bound: Option<(u32, f32)>,
    pub(super) switches: Switches,
    /// When the picture began asking (its stages' clock).
    pub(super) began: Instant,
    pub(super) picture: Picture<'a>,
    /// FINE-BOOKS C4: the region round `view` a static list is made for ([`Guard`]); the
    /// dynamic list ignores it. [`Guard::EXACT`] everywhere today.
    pub(super) guard: Guard,
    /// FINE-BOOKS C4: the device epoch the list is made against ([`FineLists::fits`]); P3's
    /// lister bumps it on a fault, a forget or a whole model set. 0 today.
    pub(super) epoch: u64,
    /// TRI-WHY: keep the list's drawn entries for a counted frame ([`census`]): every draw
    /// kept as a direct one too (the steps as ever), and one [`census::CensusEntry`] an entry.
    pub(super) census: bool,
    /// CULL-SIZE: the oracle armed by the last census, while the picture's camera and size are
    /// its list's (`None` for every list but a probe's, and for a census job).
    pub(super) oracle: Option<Arc<census::Oracle>>,
}

/// **FINE-BOOKS C4: the guard region a static list is made for**, round its camera: any eye
/// within `eye` voxels of the list's, the camera turned by at most `turn` radians (about any
/// axis, roll too), the same projection ([`FineLists::fits`]). A list made with a guard holds
/// everything such a camera's exact list draws: its frustum tests take every box out by the
/// most a camera plane can move against it, its facing tests keep what any eye in the ball can
/// see, its layered cover keeps the levels any depth in reach shows, its mapped sun keeps the
/// casters any receiver tile in reach asks, and its screen tiles are the whole screen. Its
/// level picks, plant copies and fades stay the list camera's (a change still cross-fades).
/// [`Guard::EXACT`] (zero) is the list for its own camera alone, byte for byte today's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Guard {
    /// The eye ball's radius, voxels.
    pub(super) eye: f32,
    /// The turn angle, radians.
    pub(super) turn: f32,
}

impl Guard {
    pub(super) const EXACT: Guard = Guard { eye: 0.0, turn: 0.0 };

    /// Whether it is the list for its own camera alone.
    pub(super) fn is_exact(self) -> bool {
        !(self.eye > 0.0) && !(self.turn > 0.0)
    }

    fn eye(self) -> f32 {
        if self.eye > 0.0 { self.eye } else { 0.0 }
    }

    /// The most a unit vector moves under a turn of at most `turn`: `2 sin(turn / 2)`.
    fn chord(self) -> f32 {
        if self.turn > 0.0 { 2.0 * (0.5 * self.turn).min(std::f32::consts::FRAC_PI_2).sin() } else { 0.0 }
    }

    /// The most HORIZON's bend point (rigid with the camera, `bend.at`) moves under the guard,
    /// voxels; zero when flat.
    fn bend_pad(self, view: &CoreView) -> f32 {
        if view.bend.is_flat() {
            return 0.0;
        }
        let [ax, az] = view.bend.at;
        let d = (view.eye[0] - ax).hypot(view.eye[2] - az).hypot(view.eye[1]);
        self.eye() + self.chord() * (d + self.eye())
    }

    /// **The lap margin's widening**: laps are the copies of the world (widened 48 and this)
    /// the frustum cut by the slab meets. Every point of a guard camera's frustum lies within
    /// `R + chord (reach)` of the point with the same camera coordinates in the list camera's,
    /// so the list's laps widened by that hold the guard camera's ([`super::super::mesh_core::
    /// laps`]); on a torus a lap is kept by its box ([`GuardPlanes::in_view`]'s law), whose
    /// farthest corner grows with the margin itself, so the margin is solved for that.
    fn lap_pad(self, view: &CoreView, (w, h, d): (u32, u32, u32), base: f32) -> f32 {
        if self.is_exact() {
            return 0.0;
        }
        let (r, s) = (self.eye(), self.chord());
        let reach = if view.rays.reach.is_finite() { view.rays.reach } else { 1.0e6 };
        let side = |n: u32| n as f32 + 2.0 * base;
        let diag = (side(w).powi(2) + side(h).powi(2) + side(d).powi(2)).sqrt();
        let shrink = (1.0 - 2.0 * 3f32.sqrt() * s).max(0.25);
        (r + s * (reach + base + diag + r) + self.bend_pad(view)) / shrink + 1.0
    }

    /// **The facing tests' eye**: any eye in the ball round the camera's (a parallel camera
    /// turned has no direction to test: `None`, every direction kept).
    fn toward(self, toward: Toward) -> Option<Toward> {
        match toward {
            Toward::Eye(eye) if self.eye > 0.0 => Some(Toward::Ball(eye, self.eye * (1.0 + 1e-5) + 1e-4)),
            Toward::Along(_) if self.turn > 0.0 => None,
            t => Some(t),
        }
    }

    /// **Whether `pic` lies inside this guard round `list`**: the same slice, haze and bend
    /// (but for its point, which moves with the camera and must stay within the bend's pad),
    /// its eye within `eye`, its turn within `turn`, and its projection the same (the
    /// view-projection over the camera's own frame).
    fn admits(self, list: &CoreView, pic: &CoreView) -> bool {
        if pic.slice != list.slice || pic.haze_full.to_bits() != list.haze_full.to_bits()
            || horizon_bend(pic.bend, list.bend.at) != list.bend
        {
            return false;
        }
        let gap = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        if !list.bend.is_flat() && gap(pic.bend.at, list.bend.at) > self.bend_pad(list) {
            return false;
        }
        let (a, b) = (CameraFrame::of(list), CameraFrame::of(pic));
        if a.parallel != b.parallel || dist(a.centre, b.centre) > self.eye() * (1.0 + 1e-6) + 1e-6 {
            return false;
        }
        // A turn by φ moves the frame by |Qa - Qb| = 2 √2 sin(φ / 2).
        let frob = (0..3).map(|i| dist(a.axes[i], b.axes[i]).powi(2)).sum::<f32>().sqrt();
        let turned = 2.0 * (frob / (2.0 * 2f32.sqrt())).min(1.0).asin();
        if turned > self.turn.max(0.0) + 1e-5 {
            return false;
        }
        // BOOKS-FIX: each entry judged against its own rounding (the sum of its terms' sizes),
        // not the largest entry: a parallel camera's axis entries are ~2/height beside the
        // centre's w = 1, so a scale by the largest let a zoom of a fifth through. The same
        // projection over a moved or turned frame differs only by rounding; a zoom, a field
        // of view or an aspect change moves an axis entry by far more than that.
        let (pa, pb) = (a.projection(list), b.projection(pic));
        let (ra, rb) = (a.rounding(list), b.rounding(pic));
        (0..4).all(|c| (0..4).all(|r| (pa[c][r] - pb[c][r]).abs() <= 1e-4 * (ra[c][r] + rb[c][r]) + 1e-12))
    }
}

fn horizon_bend(b: super::horizon::Bend, at: [f32; 2]) -> super::horizon::Bend {
    super::horizon::Bend { at, ..b }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    eye_dist2(a, b).sqrt()
}

/// FINE-BOOKS C4: a camera's own frame: its centre (the perspective eye, a parallel camera's
/// middle) and orthonormal right, up and forward.
struct CameraFrame {
    centre: [f32; 3],
    axes: [[f32; 3]; 3],
    parallel: bool,
}

impl CameraFrame {
    fn of(view: &CoreView) -> CameraFrame {
        let m = view.view_proj;
        let parallel = m[0][3] == 0.0 && m[1][3] == 0.0 && m[2][3] == 0.0;
        let f = unit(view.forward).unwrap_or([0.0, 0.0, 1.0]);
        let step = if parallel { view.rays.origin_x } else { view.rays.dir_x };
        let along = step[0] * f[0] + step[1] * f[1] + step[2] * f[2];
        let r = unit(sub(step, [f[0] * along, f[1] * along, f[2] * along])).unwrap_or_else(|| view_side(view));
        CameraFrame { centre: view.eye, axes: [r, cross(f, r), f], parallel }
    }

    /// The view-projection over the frame (its columns: the axes' and the centre's clip).
    fn projection(&self, view: &CoreView) -> [[f32; 4]; 4] {
        let [r, u, f] = self.axes;
        [transform(&view.view_proj, r, 0.0), transform(&view.view_proj, u, 0.0), transform(&view.view_proj, f, 0.0),
            transform(&view.view_proj, self.centre, 1.0)]
    }

    /// BOOKS-FIX: each [`Self::projection`] entry's size before cancellation (`|M| |v|`): the
    /// scale its rounding is relative to.
    fn rounding(&self, view: &CoreView) -> [[f32; 4]; 4] {
        let m = view.view_proj.map(|c| c.map(f32::abs));
        let [r, u, f] = self.axes.map(|a| a.map(f32::abs));
        [transform(&m, r, 0.0), transform(&m, u, 0.0), transform(&m, f, 0.0), transform(&m, self.centre.map(f32::abs), 1.0)]
    }
}

/// **FINE-BOOKS C4: a list's frustum tests**: the view's planes ([`ViewPlanes`]), each box
/// taken out first by the most any camera plane can move against it under the [`Guard`]. A
/// guard camera's plane is the list camera's moved rigidly: for unit normals `n'` (the turned
/// `n`) and a point `p`, `n.(p - e) >= n'.(p - e') - |n - n'| |p - e'| - |e - e'|`, so a box
/// any of whose corners passes `n'` passes `n` once every corner moves out by `R + chord
/// (d + R)` (`d` the box's farthest corner from the list's eye): each corner of the widened
/// box moves at least that far along any unit normal. A HORIZON bend adds the most its point
/// moves. Exact (no widening at all) with [`Guard::EXACT`].
pub(super) struct GuardPlanes<'a> {
    pub(super) view: &'a CoreView,
    planes: ViewPlanes<'a>,
    /// The list's eye, the margin at it, and the margin's growth a voxel of distance.
    pad: Option<([f32; 3], f32, f32)>,
}

impl<'a> GuardPlanes<'a> {
    pub(super) fn new(view: &'a CoreView, guard: Guard) -> Self {
        let pad = (!guard.is_exact()).then(|| {
            let (r, s) = (guard.eye(), guard.chord());
            // Room for rounding: the list's planes and a guard camera's are each rounded.
            let slack = 1e-4 * (1.0 + view.eye.iter().map(|v| v.abs()).sum::<f32>());
            (view.eye, r + s * r + guard.bend_pad(view) + slack, s + 1e-5)
        });
        GuardPlanes { view, planes: ViewPlanes::new(view), pad }
    }

    /// The view's own planes, unwidened.
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn exact(view: &'a CoreView) -> Self {
        GuardPlanes::new(view, Guard::EXACT)
    }

    /// The margin a box `lo..hi` moves out by (zero exact).
    fn margin(&self, lo: [f32; 3], hi: [f32; 3]) -> f32 {
        let Some((e, base, slope)) = self.pad else { return 0.0 };
        let far = (0..3).map(|k| (lo[k] - e[k]).abs().max((hi[k] - e[k]).abs()).powi(2)).sum::<f32>().sqrt();
        base + slope * far
    }

    /// **The margin round a sphere** (centre `c`, radius `r`): how far a guard camera's depth
    /// or plane can move against any of its points (zero exact).
    pub(super) fn sphere_pad(&self, c: [f32; 3], r: f32) -> f32 {
        let Some((e, base, slope)) = self.pad else { return 0.0 };
        base + slope * (dist(c, e) + r)
    }

    /// Whether the box may be in view of any camera of the guard ([`ViewPlanes::in_view`]).
    #[inline]
    pub(super) fn in_view(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        if self.pad.is_none() {
            return self.planes.in_view(lo, hi);
        }
        let m = self.margin(lo, hi);
        self.planes.in_view(lo.map(|v| v - m), hi.map(|v| v + m))
    }
}

/// **FINE-BOOKS C4: what a list was made for** ([`FineLists::fits`]).
#[derive(Clone, Copy, Debug)]
struct Fit {
    view: CoreView,
    size: (u32, u32),
    lod_size: (u32, u32),
    switches: Switches,
    epoch: u64,
    guard: Guard,
    /// The sun map's window its casts were laid out in.
    window: Option<super::fine_sun::SunWindow>,
    /// A cap (the instances', the entries' or the casts' room) cut it: it holds the nearest
    /// for its own camera, nothing more, so it fits its own view alone.
    capped: bool,
}

/// FINE-BOOKS: one device step a build recorded ([`Record`]).
#[derive(Clone, Debug, PartialEq)]
enum Op {
    /// The recorded bytes `at..at + len` into `to` from `offset`.
    Write { to: Dev, offset: u64, at: usize, len: usize },
    Remake { to: Dev, size: u64 },
    Grow { size: u64 },
    Repack { size: u64, moves: Vec<(u64, u64, u64)> },
}

/// **FINE-BOOKS: the sink that keeps a build's device work**, in order, its bytes in one
/// pool, for [`FinePass::install`] to make on the device in the same order.
#[derive(Default)]
pub(super) struct Record {
    ops: Vec<Op>,
    bytes: Vec<u8>,
}

impl FineSink for Record {
    fn write(&mut self, to: Dev, offset: u64, bytes: &[u8]) {
        self.ops.push(Op::Write { to, offset, at: self.bytes.len(), len: bytes.len() });
        self.bytes.extend_from_slice(bytes);
    }

    fn remake(&mut self, to: Dev, size: u64) {
        self.ops.push(Op::Remake { to, size });
    }

    fn grow_arena(&mut self, size: u64) {
        self.ops.push(Op::Grow { size });
    }

    fn repack_arena(&mut self, size: u64, moves: &[(u64, u64, u64)]) {
        self.ops.push(Op::Repack { size, moves: moves.to_vec() });
    }
}

impl Record {
    /// Every recorded step into `sink`, in the order recorded.
    pub(super) fn apply(&self, sink: &mut impl FineSink) {
        for op in &self.ops {
            match *op {
                Op::Write { to, offset, at, len } => sink.write(to, offset, &self.bytes[at..at + len]),
                Op::Remake { to, size } => sink.remake(to, size),
                Op::Grow { size } => sink.grow_arena(size),
                Op::Repack { size, ref moves } => sink.repack_arena(size, moves),
            }
        }
    }
}

/// **FINE-BOOKS: one whole update**: a list with the device writes it was built against
/// ([`FineBooks::record`], [`FinePass::install`]).
pub(super) struct FineUpdate {
    writes: Record,
    lists: FineLists,
}

/// MODELS-SHADOW: the sun map's part of a list ([`SunFrame`] without its pipeline).
pub(super) struct SunList {
    window: super::fine_sun::SunWindow,
    draws: Vec<Draw>,
    steps: Option<Vec<Step>>,
    casters: u32,
    faces: u64,
    whole: u64,
}

/// **FINE-BOOKS: one built list**: everything a frame draws that is not a device handle, with
/// the frame's stats and picks. The device writes it names went to the build's sink.
pub(super) struct FineLists {
    draws: Vec<Draw>,
    /// PIC-FINE: each layer's steps over the indirect records (`None`: every draw direct).
    steps: Option<[Vec<Step>; 3]>,
    layers: [bool; 3],
    has_cover: bool,
    figs: Vec<[u32; 12]>,
    /// FINE-BOOKS C3: a merged list's static figure rows and the row they start at (`figs`
    /// holds the dynamic list's, from row 0).
    more_figs: Option<(u32, Vec<[u32; 12]>)>,
    /// FINE-BOOKS C3: merged from a static and a dynamic list ([`Step::Dyn`] names records of
    /// [`Dev::DynArgs`]).
    merged: bool,
    hidden: Vec<bool>,
    b_spheres: Vec<([f32; 3], f32)>,
    a_spheres: Vec<([f32; 3], f32)>,
    a_sphere_ends: Vec<usize>,
    handing: Vec<(u32, [f32; 2])>,
    casting_plants: Vec<u32>,
    hidden_plants: Vec<HiddenPlant>,
    sun: Option<SunList>,
    /// The screen tiles the frame asks for, when it marks them.
    needs: Vec<super::layer_b::Need>,
    /// LIVE's jobs, finished on the device, over the laps' shifts.
    live: Option<super::fine_live::LiveBatch>,
    lap_shifts: Vec<(f32, f32)>,
    /// Whether an instance took a model for the first time (the frame is not kept).
    new_swap: bool,
    stats: FineStats,
    cpu: FineCpu,
    picks: Vec<FinePick>,
    /// FINE-BOOKS C4: what it was made for (a merged list's: its static list's).
    fit: Fit,
    /// TRI-WHY: its drawn entries, when it was made for a census ([`Job::census`]).
    census: Option<Box<census::CensusList>>,
    /// HIDDEN-CULL: the camera instances its camera records name (each record's run ends within
    /// them; a merged list's, both lists').
    cull_rows: u32,
}

/// FINE-BOOKS C3: the dynamic list's records' first room ([`Dev::DynArgs`]).
const DYN_ARGS_ROOM: u64 = 64;

impl FineLists {
    /// **FINE-BOOKS C3: one frame's list from a static list `s` and a dynamic list `d`** built
    /// for the same picture, each in its own part ([`Part`]): the static draws first in each
    /// layer, then the dynamic ones (their multi-draws over [`Dev::DynArgs`], their direct
    /// draws after the static ones'); the static figure rows past the dynamic prefix; the
    /// static picks first (a grown plant's entry keeps its pick ordinal); spheres, tiles,
    /// casts and stats together. Where the whole list's draws met in one layer, depth decides
    /// as it did, though their order may differ.
    pub(super) fn merge(mut s: FineLists, d: FineLists) -> FineLists {
        fn shifted(steps: Vec<Step>, direct: u32) -> impl Iterator<Item = Step> {
            steps.into_iter().map(move |step| match step {
                Step::Multi { first, count } => Step::Dyn { first, count },
                Step::Skin { first, count, face, skin, .. } => Step::Skin { first, count, face, skin, dynamic: true },
                Step::Direct(i) => Step::Direct(i + direct),
                Step::Dyn { .. } => unreachable!("a dynamic list's own steps"),
            })
        }
        let direct = s.draws.len() as u32;
        s.steps = match (s.steps, d.steps) {
            (Some(mut a), Some(b)) => {
                for (a, b) in a.iter_mut().zip(b) {
                    a.extend(shifted(b, direct));
                }
                Some(a)
            }
            (a, _) => a,
        };
        s.draws.extend(d.draws);
        for (a, b) in s.layers.iter_mut().zip(d.layers) {
            *a |= b;
        }
        let static_figs = std::mem::replace(&mut s.figs, d.figs);
        s.more_figs = Some((Part::Static.figs().0 as u32, static_figs));
        s.merged = true;
        let mut hidden = d.hidden;
        for (h, &o) in hidden.iter_mut().zip(&s.hidden) {
            *h |= o;
        }
        s.hidden = hidden;
        s.b_spheres.extend(d.b_spheres);
        let before = s.a_spheres.len();
        s.a_spheres.extend(d.a_spheres);
        s.a_sphere_ends.extend(d.a_sphere_ends.into_iter().map(|e| e + before));
        s.handing.extend(d.handing);
        s.casting_plants.extend(d.casting_plants);
        s.casting_plants.sort_unstable();
        s.casting_plants.dedup();
        s.hidden_plants.extend(d.hidden_plants);
        s.sun = match (s.sun, d.sun) {
            (Some(mut a), Some(b)) => {
                let direct = a.draws.len() as u32;
                a.steps = match (a.steps, b.steps) {
                    (Some(mut x), Some(y)) => {
                        x.extend(shifted(y, direct));
                        Some(x)
                    }
                    (x, _) => x,
                };
                a.draws.extend(b.draws);
                a.casters += b.casters;
                a.faces += b.faces;
                a.whole += b.whole;
                Some(a)
            }
            (None, Some(mut b)) => {
                b.steps = b.steps.map(|y| shifted(y, 0).collect());
                Some(b)
            }
            (a, None) => a,
        };
        s.needs.extend(d.needs);
        s.cull_rows = s.cull_rows.max(d.cull_rows);
        s.live = d.live;
        s.lap_shifts = d.lap_shifts;
        s.new_swap |= d.new_swap;
        s.stats.add(&d.stats);
        s.cpu.add(&d.cpu);
        s.picks.extend(d.picks);
        // TRI-WHY: the static list's census whole only when it was made with one.
        s.census = match (s.census, d.census) {
            (Some(mut a), Some(b)) => {
                a.entries.extend(b.entries);
                Some(a)
            }
            (None, Some(mut b)) => {
                b.whole = false;
                Some(b)
            }
            (a, None) => a,
        };
        s
    }

    /// **FINE-BOOKS C4: whether this list may be drawn for `view`** (the picture's centred
    /// view, as the reuse key takes it): made for the same target and level sizes, switches
    /// and device epoch, and `view` inside its guard ([`Guard`]: the eye within its radius,
    /// the turn within its angle, the same projection, slice, haze and bend). An exact list
    /// fits its own view alone, as does a list a cap cut ([`Self::capped`]). A cut, a resize, a
    /// switch or an epoch change is refused.
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn fits(&self, view: &CoreView, size: (u32, u32), lod_size: (u32, u32), switches: Switches, epoch: u64) -> bool {
        let f = &self.fit;
        if size != f.size || lod_size != f.lod_size || switches != f.switches || epoch != f.epoch {
            return false;
        }
        if f.guard.is_exact() || f.capped {
            return *view == f.view;
        }
        f.guard.admits(&f.view, view)
    }

    /// FINE-BOOKS C4: whether its sun casts were laid out in `window` (the picture's sun map
    /// window: a static list's casts drawn into another window would land in the wrong texels).
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn fits_sun(&self, window: Option<super::fine_sun::SunWindow>) -> bool {
        self.fit.window == window
    }

    /// The guard it was made with.
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn guard(&self) -> Guard {
        self.fit.guard
    }

    /// FINE-BOOKS C4: a cap cut it (it fits its own view alone): P3's lister then narrows its
    /// guard or builds for the picture's camera.
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn capped(&self) -> bool {
        self.fit.capped
    }

    /// **FINE-BOOKS C4, for P3's install: every plant whose stand `changed` since the
    /// publication the list was built from is shown coarse again**: its slot leaves the hidden
    /// plants (the core's plant pass then draws its cells), the handovers and the plants whose
    /// coarse shadow the fine casts stand in for. A slot is the plant's number in the plant
    /// pass's list (`FinePlace::{Plant, Grown}::plant`, the feed's `PlantSlot::plant`), so a
    /// number now naming another stand, or none, is changed. How many slots were shown.
    #[cfg_attr(not(test), allow(dead_code))] // FINE-BOOKS C4: P3's interface (its lister calls it)
    pub(super) fn show_changed_stands(&mut self, changed: impl Fn(u32) -> bool) -> usize {
        let before = self.hidden_plants.len();
        self.hidden_plants.retain(|h| !changed(h.slot));
        self.handing.retain(|w| !changed(w.0 >> 8));
        self.casting_plants.retain(|&slot| !changed(slot));
        before - self.hidden_plants.len()
    }
}

/// **FINE-BOOKS C4: the sun map's receiver tiles a guard camera can ask**. `shadow_tiles`
/// asks the tiles under the view's frustum cut by the slab (y in -1..h + 1), projected along
/// the sun. Every point of a guard camera's frustum lies within `g = R + chord (reach + R)` of
/// the point with the same camera coordinates in the list camera's, which lies in the list
/// camera's frustum cut by the slab widened by `g`; projected along the sun it moves by at
/// most `g (1 + |slope|)`. So: `frame`'s own tiles a tile each way (round the map), and every
/// tile under the list camera's frustum cut by the widened slab, widened by that. Unchanged
/// without receiver tiles.
fn widen_receivers(frame: &super::life::raster_sun::Frame, view: &CoreView, guard: Guard, world: World) -> super::life::raster_sun::Frame {
    let mut out = frame.clone();
    let (Some(win), Some((xs, zs))) = (frame.window, out.receiver_axes.as_mut()) else { return out };
    let reach = if view.rays.reach.is_finite() { view.rays.reach } else { 1.0e6 };
    let g = guard.eye() + guard.chord() * (reach + guard.eye()) + guard.bend_pad(view) + 1.0;
    // A tile each way round the map.
    let dilate = |active: &mut Vec<bool>| {
        let n = active.len();
        if n > 0 {
            let was = active.clone();
            for (i, v) in active.iter_mut().enumerate() {
                *v = was[(i + n - 1) % n] || was[i] || was[(i + 1) % n];
            }
        }
    };
    dilate(xs);
    dilate(zs);
    // The tiles over `lo..hi` voxels (`origin`, `scale` texels a voxel), round the map.
    let mark = |active: &mut Vec<bool>, lo: f64, hi: f64, origin: f32, scale: f32| {
        let n = active.len() as i64;
        if n == 0 {
            return;
        }
        let a_voxel = f64::from(scale) * n as f64 / f64::from(frame.side);
        let first = ((lo - f64::from(origin)) * a_voxel).floor().clamp(-1e12, 1e12) as i64;
        let end = ((hi - f64::from(origin)) * a_voxel).ceil().clamp(-1e12, 1e12) as i64;
        for i in first..end.min(first + n) {
            active[i.rem_euclid(n) as usize] = true;
        }
    };
    let (h, d) = (world.height as f32, world.depth as f32);
    if let Some((ex, ez)) = super::super::mesh_core::projected_extents(view, h, (!world.wrap_z).then_some(d), 1.0 + g, [win.a, win.b]) {
        let (mx, mz) = (f64::from(g * (1.0 + win.a.abs())) + 1.0, f64::from(g * (1.0 + win.b.abs())) + 1.0);
        mark(xs, ex[0] - mx, ex[1] + mx, win.x0, win.kx);
        mark(zs, ez[0] - mz, ez[1] + mz, win.z0, win.kz);
    }
    out
}

impl FineStats {
    /// FINE-BOOKS C3: `o`'s counts added (a merged frame's); the model and arena bytes are
    /// the static books', kept.
    fn add(&mut self, o: &FineStats) {
        let FineStats {
            instances, entries, draws, candidates, calls, passed, per_level, fading, faces, faces_whole, records, dropped,
            model_bytes: _, arena_bytes: _, bones, live, style_fading, casters, cast_faces, cast_faces_whole, upload_bytes,
            plant_candidates, plant_entries, plants_seen, plants_drawn, plants_cut, plant_faces, plant_nearest_copy_faces,
            oracle_skipped, oracle_refused,
        } = *o;
        self.instances += instances;
        self.entries += entries;
        self.draws += draws;
        self.candidates += candidates;
        self.calls += calls;
        self.passed += passed;
        for (a, b) in self.per_level.iter_mut().zip(per_level) {
            *a += b;
        }
        self.fading += fading;
        self.faces += faces;
        self.faces_whole += faces_whole;
        self.records += records;
        self.dropped += dropped;
        self.bones += bones;
        self.live += live;
        self.style_fading += style_fading;
        self.casters += casters;
        self.cast_faces += cast_faces;
        self.cast_faces_whole += cast_faces_whole;
        self.upload_bytes += upload_bytes;
        self.plant_candidates += plant_candidates;
        self.plant_entries += plant_entries;
        self.plants_seen += plants_seen;
        self.plants_drawn += plants_drawn;
        self.plants_cut += plants_cut;
        self.plant_faces += plant_faces;
        self.plant_nearest_copy_faces += plant_nearest_copy_faces;
        self.oracle_skipped += oracle_skipped;
        self.oracle_refused += oracle_refused;
    }
}

impl FineCpu {
    /// FINE-BOOKS C3: `o`'s times and counts added (a merged frame's two builds).
    fn add(&mut self, o: &FineCpu) {
        let add = |a: &mut [u32], b: &[u32]| a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        add(&mut self.stage_us, &o.stage_us);
        add(&mut self.walk_us, &o.walk_us);
        add(&mut self.draws_us, &o.draws_us);
        add(&mut self.fine_helper_us, &o.fine_helper_us);
        self.rows_made += o.rows_made;
        self.cover_walked += o.cover_walked;
        self.plant_rows_made += o.plant_rows_made;
        self.plant_rows_sent += o.plant_rows_sent;
        self.plant_writes += o.plant_writes;
        self.plant_growth += o.plant_growth;
        self.plant_glow += o.plant_glow;
        self.plant_handover += o.plant_handover;
        self.plant_rows_checked += o.plant_rows_checked;
        self.plant_rows_verified += o.plant_rows_verified;
    }
}

/// PIC-FINE: the most slots of `unit` bytes a model arena may hold on this device.
fn arena_most(gpu: &Gpu, unit: u64) -> u64 {
    let limits = gpu.device.limits();
    (limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) / unit).min(u64::from(u32::MAX >> 2))
}

impl FineBooks {
    #[allow(clippy::too_many_arguments)]
    fn new(scene: FineScene, models: Vec<ModelGpu>, slots: Slots, arena_size: u64, arena_most: u64, args_room: u64, model_bytes: u64,
        cover_data: resident::CoverData) -> FineBooks {
        let has_figures = scene.instances.iter().any(|i| matches!(i.place, FinePlace::Figure { .. }));
        let has_plants = scene.instances.iter().any(|i| matches!(i.place, FinePlace::Plant { plant: Some(_), .. } | FinePlace::Grown { plant: Some(_), .. }));
        let has_casters = scene.instances.iter().any(|i| !matches!(i.place, FinePlace::Meadow { .. }));
        let first = MeadowGrid::start(&scene.instances);
        let n_models = models.len();
        FineBooks {
            models,
            slots,
            arena_size,
            arena_most,
            args_room,
            model_bytes,
            arena_grows: 0,
            arena_shrinks: 0,
            scene,
            poses: Vec::new(),
            poses_moved: false,
            history: Histories::default(),
            styles: FxHashMap::default(),
            appeared: FxHashMap::default(),
            keys_changed: true,
            lap_buf: Vec::new(),
            cands: Cands::default(),
            near_buf: Vec::new(),
            plant_copies: PlantCopies::default(),
            plant_draws: Vec::new(),
            order_buf: Vec::new(),
            sort_buf: Vec::new(),
            entry_buf: resident::EntryRows::default(),
            cover_data,
            arg_buf: Vec::new(),
            layer_args: Vec::new(),
            picks: Vec::new(),
            spare_picks: Vec::new(),
            inputs: 0,
            has_figures,
            has_plants,
            has_casters,
            meadow_grid: MeadowGrid { first, ..MeadowGrid::default() },
            grid_dirty: GridDirty { all: true, ..GridDirty::default() },
            cover_chunks: Vec::new(),
            cover_settled: Vec::new(),
            plant_projections: Vec::new(),
            helpers: None,
            forgot: false,
            plant_timing: PlantTiming::default(),
            part: Part::Whole,
            model_gens: vec![1; n_models],
            gen_next: 2,
        }
    }

    /// FINE-BOOKS C3: the dynamic books beside `from` (the static books): no instance yet, its
    /// models a mirror of `from`'s ([`Self::mirror_models`]), its lists in the dynamic part.
    /// It puts no model and owns no arena slot: model puts are the static books'.
    fn dynamic(from: &FineBooks) -> FineBooks {
        let scene = FineScene { look: from.scene.look, level: from.scene.level, live: from.scene.live.clone(), ..FineScene::default() };
        let mut books = FineBooks::new(scene, Vec::new(), Slots::new(0, 0), from.arena_size, 0, DYN_ARGS_ROOM, 0, resident::CoverData::new());
        books.model_gens.clear();
        books.set_part(Part::Dynamic);
        books.mirror_models(from);
        books
    }

    /// FINE-BOOKS C3: the part its lists fill.
    fn set_part(&mut self, part: Part) {
        self.part = part;
        self.cover_data.set_region(part.rows().0 as u32, part != Part::Dynamic);
        self.inputs += 1;
    }

    /// FINE-BOOKS C3: model `index`'s generation moved (every model's with `None`).
    fn bump(&mut self, index: Option<usize>) {
        self.model_gens.resize(self.models.len(), 0);
        match index {
            Some(i) => self.model_gens[i] = self.gen_next,
            None => self.model_gens.fill(self.gen_next),
        }
        self.gen_next += 1;
    }

    /// **FINE-BOOKS C3: the dynamic books' models brought up to `from`'s**: each model whose
    /// generation moved copied (a [`Model`] shares its levels, so a copy is its name, palette
    /// and level table), with its place in the arena. The dynamic list names the arena's faces
    /// and palette rows as the static books last placed them; P3's install carries these.
    fn mirror_models(&mut self, from: &FineBooks) {
        let n = from.models.len();
        let mut changed = self.models.len() != n;
        self.scene.models.truncate(n);
        self.models.truncate(n);
        self.model_gens.truncate(n);
        for i in 0..n {
            let born = from.model_gens.get(i).copied().unwrap_or(0);
            if self.model_gens.get(i) == Some(&born) {
                continue;
            }
            let (model, gpu) = (from.scene.models[i].clone(), from.models[i].copy());
            if i < self.models.len() {
                (self.scene.models[i], self.models[i], self.model_gens[i]) = (model, gpu, born);
            } else {
                self.scene.models.push(model);
                self.models.push(gpu);
                self.model_gens.push(born);
            }
            changed = true;
        }
        self.arena_size = from.arena_size;
        if changed {
            self.inputs += 1;
        }
    }

    /// MODELS-WORLD: a whole new list of models, uploaded afresh into an arena of
    /// `arena_size` bytes (their places `gpu`, its slots `slots`).
    fn set_models(&mut self, models: Vec<Model>, gpu: Vec<ModelGpu>, slots: Slots, arena_size: u64, model_bytes: u64) {
        self.models = gpu;
        self.slots = slots;
        self.arena_size = arena_size;
        self.model_bytes = model_bytes;
        // FINE-PLANTS-6: a fresh arena holds no entries yet (FINE-MOVE: the next frame writes all).
        self.entry_buf.clear();
        self.scene.models = models;
        self.grid_dirty.all = true;
        self.inputs += 1;
        self.bump(None);
    }

    /// BOOKS-FIX: the instances taken out (to move them to other books), leaving none, with the
    /// meadow grid's start and tiles reset to match the empty list (a start kept from the old
    /// list would slice past the end of the next).
    fn take_instances(&mut self) -> Vec<FineInstance> {
        self.meadow_grid.first = 0;
        self.grid_dirty.all = true;
        std::mem::take(&mut self.scene.instances)
    }

    /// A new list of instances (and look), keeping each key's level and fade.
    pub(super) fn set_instances(&mut self, instances: Vec<FineInstance>, look: LodLook, level: Option<u8>) {
        self.keys_changed |= !instances.iter().map(|i| i.key).eq(self.scene.instances.iter().map(|i| i.key));
        // PIC-FINE: the tiles hold the layered meadow instances alone (by index); the
        // animals moving every frame leave them be.
        let meadow = |i: &FineInstance| match i.place {
            FinePlace::Meadow { pos, layered: true, still } => Some((i.model, pos, still)),
            _ => None,
        };
        // Compare in grid order. A changing prefix of figures and grown
        // plants changes the draw indices, but moves no cover in the world.
        let first = MeadowGrid::start(&instances);
        let after = &instances[first..];
        let before = &self.scene.instances[self.meadow_grid.first..];
        self.meadow_grid.first = first;
        if after.len() != before.len() {
            self.grid_dirty.all = true;
        } else if !self.grid_dirty.all {
            let changed = after.iter().zip(before).enumerate().filter(|(_, (a, b))| meadow(a) != meadow(b)).map(|(n, _)| n);
            self.grid_dirty.instances.extend(changed);
        }
        if instances != self.scene.instances || look != self.scene.look || level != self.scene.level {
            self.inputs += 1;
            self.has_figures = instances.iter().any(|i| matches!(i.place, FinePlace::Figure { .. }));
            self.has_plants = instances.iter().any(|i| matches!(i.place, FinePlace::Plant { plant: Some(_), .. } | FinePlace::Grown { plant: Some(_), .. }));
            self.has_casters = instances.iter().any(|i| !matches!(i.place, FinePlace::Meadow { .. }));
        }
        self.scene.instances = instances;
        self.scene.look = look;
        self.scene.level = level;
    }

    /// The skinning rows the posed instances name this frame ([`FinePlace::Posed`]).
    pub(super) fn set_poses(&mut self, rows: Vec<[[f32; 4]; 3]>) {
        if self.poses != rows {
            self.poses_moved = true;
            self.inputs += 1;
        }
        self.poses = rows;
    }

    /// Forget every instance's level and style (the next frame picks afresh, with no fades).
    pub(super) fn forget_levels(&mut self) {
        self.history.rows.iter_mut().for_each(InstanceHistory::forget_model_and_level);
        self.styles.clear();
        self.appeared.clear();
        self.forgot = true;
        self.inputs += 1;
    }

    /// LIVE-WARM-2: whether a frame asks for LIVE's arm, which the pass builds itself when no
    /// arm was promised: the style asks it, or an instance's style still shows or fades from it.
    fn asks_live(&self, style: FineStyle, now: f64) -> bool {
        let look = self.scene.look;
        style == FineStyle::Live || self.styles.values().any(|s| s.shown() == FineStyle::Live || s.fading(now, &look))
    }

    /// **DRONE-THIRD: palette rows `first..` of model `index` set to `colours`** in place
    /// ([`FinePass::put_colours`]).
    fn put_colours(&mut self, sink: &mut impl FineSink, index: usize, first: usize, colours: &[fine::Colour]) -> bool {
        let (Some(at), Some(model)) = (self.models.get(index), self.scene.models.get_mut(index)) else { return false };
        let end = first + colours.len();
        if colours.is_empty() || end > model.palette.len() || end > at.palette_room as usize {
            return false;
        }
        model.palette[first..end].copy_from_slice(colours);
        let rows = colour_rows(colours);
        sink.write(Dev::Arena, (u64::from(at.palette) + first as u64) * 32, bytemuck::cast_slice(&rows));
        self.bump(Some(index));
        true
    }

    /// **COVER-WIRE: model `index` replaced by `model`** (or `model` added when `index` is
    /// the count), written into the pass's buffers in place: into the slots the old model held
    /// when it fits them, else (PIC-FINE) into the best-fitting free slots, the old model's
    /// given back first; when none fit, the buffers grow on the device ([`grow_arena`]). Only
    /// its own bytes go up; the instances and every key's level and fade are kept (a grown
    /// buffer is bound afresh). `false` (nothing changed): the model is skinned, or the
    /// device's limits leave no room (the caller sets the whole list again).
    pub(super) fn put_model(&mut self, sink: &mut impl FineSink, index: usize, mut model: Model) -> Result<bool> {
        ensure!(index <= self.models.len(), "model {index} past the {} models", self.models.len());
        model.sort_by_direction();
        if model.levels.iter().any(|l| !l.skin.is_empty()) {
            return Ok(false);
        }
        let faces: u32 = model.levels.iter().map(level_slots).sum();
        let colours = model.palette.len() as u32;
        // A failed placement restores the old ranges before growth or refusal.
        let old = self.models.get(index).map(|o| (o.face_at, o.face_room, o.palette, o.palette_room));
        let placed = match place(&mut self.slots, old, faces, colours) {
            Some(p) => p,
            None => {
                let Some(size) = grow_arena(&mut self.slots, faces + PAL_ALIGN * (colours + 1), 8, self.arena_most) else {
                    return Ok(false);
                };
                sink.grow_arena(size);
                self.arena_size = size.max(16);
                self.arena_grows += 1;
                let Some(p) = place(&mut self.slots, old, faces, colours) else { return Ok(false) };
                p
            }
        };
        let (first, _, palette, _) = placed;
        // Each level straight from the model into the queue's staging (no packed copy first).
        let mut at = u64::from(first);
        for l in &model.levels {
            if !l.faces.is_empty() {
                sink.write(Dev::Arena, at * 8, bytemuck::cast_slice(&l.faces));
            }
            at += l.faces.len() as u64;
            // QUAD-MERGE: its quads after its faces.
            if !l.quads.is_empty() {
                let words: Vec<[u32; 2]> = level_words(l).skip(l.faces.len()).collect();
                sink.write(Dev::Arena, at * 8, bytemuck::cast_slice(&words));
            }
            at += l.quad_slots() as u64;
        }
        let rows = palette_rows(&model);
        if !rows.is_empty() {
            sink.write(Dev::Arena, u64::from(palette) * 32, bytemuck::cast_slice(&rows));
        }
        let entry = ModelGpu::new(level_table(&model, first), placed);
        // FINE-MOVE: the rows of the bricks standing on it are made again, the rest kept.
        self.grid_dirty.models.push(index);
        // Even a replacement at the same address can change a plant's level.
        self.entry_buf.invalidate_model(index);
        if index == self.models.len() {
            self.models.push(entry);
            self.scene.models.push(model);
        } else {
            self.models[index] = entry;
            self.scene.models[index] = model;
        }
        self.bump(Some(index));
        self.shrink(sink);
        self.model_bytes = (u64::from(self.slots.cap()) - self.slots.free()) * 8 - u64::from(entry_slots()) * 8;
        self.inputs += 1;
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
    fn shrink(&mut self, sink: &mut impl FineSink) {
        let cap = u64::from(self.slots.cap());
        let used = cap - self.slots.free();
        if cap * 8 <= SHRINK_FROM || (used as f64) >= SHRINK_BELOW * cap as f64 {
            return;
        }
        let models: u64 = self.models.iter().map(|m| u64::from(m.face_room) + u64::from(PAL_ALIGN * m.palette_room)).sum();
        let cap = u64::from(entry_slots() + PAL_ALIGN) + ((models as f64 * SHRINK_TO) as u64).max(16);
        let mut moves = vec![(0, 0, u64::from(entry_slots()) * 8)];
        let mut at = entry_slots();
        for m in &mut self.models {
            if m.face_room > 0 {
                moves.push((u64::from(m.face_at) * 8, u64::from(at) * 8, u64::from(m.face_room) * 8));
            }
            let shift = i64::from(at) - i64::from(m.face_at);
            for l in &mut m.levels {
                l.first = (i64::from(l.first) + shift).max(0) as u32;
                l.quad_first = (i64::from(l.quad_first) + 2 * shift).max(0) as u32;
            }
            m.face_at = at;
            at += m.face_room;
        }
        at = at.next_multiple_of(PAL_ALIGN);
        for m in &mut self.models {
            if m.palette_room > 0 {
                moves.push((u64::from(m.palette) * 32, u64::from(at) * 8, u64::from(m.palette_room) * 32));
            }
            m.palette = at / PAL_ALIGN;
            at += PAL_ALIGN * m.palette_room;
        }
        sink.repack_arena(cap * 8, &moves);
        self.arena_size = (cap * 8).max(16);
        self.slots = Slots::new(at, cap as u32);
        self.grid_dirty.all = true;
        self.entry_buf.models_repacked();
        self.arena_shrinks += 1;
        self.bump(None);
    }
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
fn level_table(m: &Model, first: u32) -> Vec<LevelGpu> {
    let mut at = first;
    m.levels.iter().map(|l| {
        let level = level_gpu(l, at, -1);
        at += level_slots(l);
        level
    }).collect()
}

/// QUAD-MERGE: the face slots level `l` takes: its faces, then its quads two a slot.
fn level_slots(l: &fine::Level) -> u32 {
    (l.faces.len() + l.quad_slots()) as u32
}

/// QUAD-MERGE: level `l`'s face slots as written: its faces, then its quad words (two a slot,
/// the last slot's second word 0 for an odd count).
fn level_words(l: &fine::Level) -> impl Iterator<Item = [u32; 2]> + '_ {
    l.faces.iter().copied().chain(l.quads.chunks(2).map(|q| [q[0], q.get(1).copied().unwrap_or(0)]))
}

/// Level `l` on the device, its faces from `first`, its skin from `skin` (-1: none).
fn level_gpu(l: &fine::Level, first: u32, skin: i32) -> LevelGpu {
    debug_assert!(fine::by_direction(&l.faces), "a level's faces are kept by direction");
    let faces = l.faces.len() as u32;
    LevelGpu {
        first,
        faces,
        skin,
        spans: fine::direction_spans(&l.faces),
        dims: l.dims,
        quad_first: 2 * (first + faces),
        quads: l.quads.len() as u32,
        quad_spans: fine::quad_spans(&l.faces, &l.quads),
    }
}

fn model_bounds(m: &Model) -> Vec<super::vine_bounds::ModelBounds> {
    if super::super::mesh_core::geometry_vine_bounds() {
        m.levels.iter().map(super::vine_bounds::ModelBounds::fine).collect()
    } else { Vec::new() }
}

fn palette_rows(m: &Model) -> Vec<[f32; 8]> {
    colour_rows(&m.palette)
}

fn colour_rows(palette: &[fine::Colour]) -> Vec<[f32; 8]> {
    palette.iter().map(|c| {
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
            levels.push(level_gpu(l, entry_slots() + faces.len() as u32, first_skin));
            faces.extend(level_words(l));
            skin.extend_from_slice(&l.skin);
        }
        let face_room = m.levels.iter().map(level_slots).sum();
        let face_at = (entry_slots() + faces.len() as u32).saturating_sub(face_room);
        models.push(ModelGpu::new(levels, (face_at, face_room, palette.len() as u32, m.palette.len() as u32)));
        palette.extend(palette_rows(m));
    }
    let face_bytes = (faces.len() * 8) as u64;
    let pal_bytes = (palette.len() * 32) as u64;
    // PAL-LIMIT: what fits the arena is the only limit (an entry's first palette row is an
    // `i32`, a face's colour a 12-bit index past it); a 2^20-row cap here refused a large
    // world's meadow bricks (1.16 million rows) and the fine pass drew nothing more. The arena
    // is bound whole, so the device's binding size bounds it, as `grow_arena` does a grown one.
    let limits = gpu.device.limits();
    let most = u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size) / 8 * 8;
    // FINE-PLANTS-6: the entries' slots, the faces, then the palette rows (the room after them:
    // the faces' and a sixteenth of it for palette rows, as when each had its own buffer).
    let pal_slots = u64::from(entry_slots()) + faces.len() as u64;
    let pal_slots = pal_slots.next_multiple_of(u64::from(PAL_ALIGN));
    let used = pal_slots + palette.len() as u64 * u64::from(PAL_ALIGN);
    ensure!(
        used * 8 <= most && used <= u64::from(u32::MAX >> 2),
        "the fine models' faces and palette rows ({} MB) pass the device's largest storage binding ({} MB)",
        used * 8 >> 20,
        most >> 20
    );
    let (pal_at, used) = (pal_slots as u32, used as u32);
    for m in &mut models {
        m.palette += pal_at / PAL_ALIGN;
    }
    // The room for later puts is spare, so it shrinks to what the device binds (a put that
    // finds none grows the arena or asks for the whole list again).
    let room = (room / 8 * 8).min((most - u64::from(used) * 8) * 16 / 17 / 8 * 8);
    let arena = storage(gpu, "core fine arena", (u64::from(used) * 8 + room + room / 16 / 32 * 32).min(most));
    let skin_bytes = (skin.len() * 16) as u64;
    let skin_buf = storage(gpu, "core fine skin", skin_bytes);
    if !skin.is_empty() {
        gpu.queue.write_buffer(&skin_buf, 0, bytemuck::cast_slice(&skin));
    }
    if !faces.is_empty() {
        gpu.queue.write_buffer(&arena, u64::from(entry_slots()) * 8, bytemuck::cast_slice(&faces));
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

/// One record per plant slot. Two fading levels share an anchor and count
/// once, even when only layer B has a nonempty span.
#[derive(Default)]
struct PlantCopy {
    slot: u32,
    at: [f32; 2],
    /// Layer A candidates before either admission limit.
    copies: u32,
    seen: bool,
    drawn: bool,
    whole: bool,
    trial: bool,
}

impl PlantCopy {
    fn record(&mut self, at: [f32; 2], layer_a: bool, stats: &mut FineStats) {
        stats.plants_seen += u32::from(!self.seen);
        self.seen = true;
        self.at = at;
        self.copies += u32::from(layer_a);
    }
}

#[derive(Default)]
struct PlantCopies {
    rows: Vec<PlantCopy>,
    /// Sparse set. An index is current only if its row names the same slot,
    /// so a new frame never has to clear the slot table.
    by_slot: Vec<u32>,
    /// A caller can supply a slot wider than the 19 bits in `plants::pack_cell`.
    wide: FxHashMap<u32, u32>,
}

impl PlantCopies {
    fn clear(&mut self) {
        self.rows.clear();
        self.wide.clear();
    }

    fn index(&self, slot: u32) -> Option<usize> {
        let i = *self.by_slot.get(slot as usize).or_else(|| self.wide.get(&slot))? as usize;
        self.rows.get(i).filter(|p| p.slot == slot).map(|_| i)
    }

    /// Record even a trial or a duplicate beyond the instance cap or without
    /// a model. Any whole instance lets a drawn copy hide that slot's cells.
    fn visit(&mut self, place: &FinePlace) -> Option<&mut PlantCopy> {
        let (slot, trial, whole) = match *place {
            FinePlace::Plant { plant: Some(slot), .. } => (slot, true, false),
            FinePlace::Grown { plant: Some(slot), ref morph, .. } if morph.handover > 0.0 =>
                (slot, false, morph.handover >= 1.0),
            _ => return None,
        };
        let i = self.index(slot).unwrap_or_else(|| {
            let i = self.rows.len();
            if slot < 1 << 19 {
                let k = slot as usize;
                if k >= self.by_slot.len() {
                    self.by_slot.resize((k + 1).next_power_of_two(), u32::MAX);
                }
                self.by_slot[k] = i as u32;
            } else {
                self.wide.insert(slot, i as u32);
            }
            self.rows.push(PlantCopy { slot, ..PlantCopy::default() });
            i
        });
        let p = &mut self.rows[i];
        p.trial |= trial;
        p.whole |= whole;
        Some(p)
    }

    fn drawn(&self, slot: u32) -> bool {
        self.index(slot).is_some_and(|i| self.rows[i].drawn)
    }

    fn copies(&self, slot: u32) -> Option<u32> {
        self.index(slot).map(|i| self.rows[i].copies).filter(|&n| n != 0)
    }

    fn mark_drawn(&mut self, slot: u32) -> bool {
        let i = self.index(slot).expect("plant entry has an anchor");
        !std::mem::replace(&mut self.rows[i].drawn, true)
    }

    /// A trial hides every lap. Otherwise only a whole, drawn plant hides
    /// its coarse cells, and only at its chosen copy's anchor.
    fn coarse_hidden(&self, drawn: u32) -> Vec<HiddenPlant> {
        let mut hidden = Vec::with_capacity(drawn as usize);
        for p in &self.rows {
            if p.trial || (p.whole && p.drawn) {
                hidden.push(HiddenPlant { slot: p.slot, at: (!p.trial).then_some(p.at) });
            }
        }
        hidden.sort_unstable_by_key(|h| h.slot);
        hidden
    }
}

/// COVER-FAULTS: **the order a frame takes its `n` instances in**: the scene's own while they
/// all fit `room`; past it, nearest `eye` first (`anchors`, one an instance, round the ring), so
/// what the room leaves out is the farthest, never what the list holds last. PLANT-CAP-2: past
/// it the plants (`plant`, one an instance; none where it is empty) come first, nearest first,
/// then the rest nearest first: a plant the room left out would fall back to its coarse cells
/// although it was asked fine, where an animal, a building or a cover brick has a look of its
/// own to fall back to (or is one of many), so the plants keep their place.
pub(super) fn draw_order(n: usize, anchors: &[[f32; 3]], plant: &[bool], eye: [f32; 3], period: [Option<f32>; 2], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    if n > room && anchors.len() == n {
        let far: Vec<f32> = anchors.iter().map(|&a| ring_dist2(eye, a, period)).collect();
        let later = |i: usize| !plant.get(i).copied().unwrap_or(false);
        order.sort_by(|&a, &b| later(a).cmp(&later(b)).then(far[a].total_cmp(&far[b])));
    }
    order
}

/// Plant placement is independent of the camera. Recreate it from the instance
/// when expanding an admitted draw instead of carrying the full entry through sorting.
fn plant_frame(root: [f32; 3], quarter: u8, plant: Option<u32>, exponent: f32, top: f32) -> ([f32; 3], [[f32; 3]; 3], [f32; 4]) {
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
    (pos, [ax, [0.0, 1.0, 0.0], az], sway)
}

#[allow(clippy::too_many_arguments)]
fn entry_of(lm: &Model, level: u8, at: [f32; 3], axes: [[f32; 3]; 3], sway: [f32; 4], bone_base: i32, local: i32, pal: i32, debug: i32, cast: [f32; 4], grown: [[u32; 4]; GROWN_WORDS], face: u32) -> EntryGpu {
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
}

/// **HIDDEN-CULL: a camera entry's sphere for the card's cull** (`life_fine_cull.wgsl`'s
/// `fineSphereBox`): the one the walk tests the instance in view by (`centre` on the entry's lap,
/// `r` round both models while one switches, [`CULL_MARGIN`] past them), its radius widened by
/// the axes' scale where they scale up, in the last word of the change chain (zero on every
/// entry that is not a grown plant's; a grown plant's keeps its own and takes no sphere). An
/// entry that sways or bends in the wind (a plant's tip, a meadow's lean) takes none: the card
/// keeps it, as the census's own count does for the meadow.
fn entry_sphere(e: &mut EntryGpu, centre: [f32; 3], r: f32, axes: [[f32; 3]; 3]) {
    if e.grown[0][0] & 1 != 0 || e.sway[2] > 0.5 || e.sway[2] < -0.5 {
        return;
    }
    let scale = axes.iter().map(|a| a.iter().map(|v| v * v).sum::<f32>().sqrt()).fold(1.0f32, f32::max);
    let radius = r * scale;
    if radius.is_finite() && radius > 0.0 && centre.iter().all(|c| c.is_finite()) {
        e.grown[GROWN_WORDS - 1] = [centre[0].to_bits(), centre[1].to_bits(), centre[2].to_bits(), radius.to_bits()];
    }
}

/// **FINE-PREP: a frame's candidate entries** (an instance's lap and level, or a cast), each
/// with its draw key and its squared distance from the eye, kept between frames for their room.
#[derive(Default)]
pub(super) struct Cands {
    key: Vec<u64>,
    dist: Vec<f32>,
    /// The walk makes full entries for posed or switching instances. Cover and grown
    /// plants expand from the original instance only after the cap and the sort.
    src: Vec<Src>,
    /// The walk's own entries ([`Src::Entry`]).
    entry: Vec<EntryGpu>,
    /// The feed slot or a departing plant's local group, [`Cands::NO_PLANT`] for other draws.
    plant: Vec<u32>,
}

/// A candidate's full entry or its source instance, lap, level and figure record.
/// A growing plant also carries the part of the pixel this level covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Src {
    Entry(u32),
    Grown { inst: u32, local: i32, lap: u16, level: u8, span: [f32; 2] },
    Cover { inst: u32, local: u32, lap: u16, level: u8, settled: bool },
}

/// Shared inputs for expanding plant and cover candidates in draw order.
pub(super) struct CoverLook<'a> {
    instances: &'a [FineInstance],
    models: &'a [Model],
    /// FINE-PLANTS-3: the models' level tables on the device (an entry's first face).
    gpu_models: &'a [ModelGpu],
    laps: &'a [(i32, i32)],
    period: (f32, f32),
    wrap_z: bool,
    focal: f32,
    debug: bool,
    cover_far_px: f32,
    timing: PlantTiming,
}

impl Cands {
    fn clear(&mut self) {
        self.key.clear();
        self.entry.clear();
        self.dist.clear();
        self.src.clear();
        self.plant.clear();
    }

    /// PLANT-CAP: what [`Self::plant`] holds for a candidate that is no grown plant's.
    const NO_PLANT: u32 = u32::MAX;
    // Feed slots fit in the pick's 19 bits. Local groups only participate in
    // the entry cap. They cannot hide, pick or move with a live plant.
    const DETACHED: u32 = 1 << 31;

    /// FINE-MOVE: a cover candidate ([`Src::Cover`]).
    fn push_cover(&mut self, key: u64, dist: f32, src: Src) {
        self.key.push(key);
        self.dist.push(dist);
        self.src.push(src);
        self.plant.push(Self::NO_PLANT);
    }

    /// PLANT-CAP: candidate `c`'s grown plant (its slot), if it is one's.
    fn plant_of(&self, c: u32) -> Option<u32> {
        self.plant.get(c as usize).copied().filter(|&p| p < Self::DETACHED)
    }

    /// Candidate `c`'s full entry, for models and copies without a resident slot.
    fn entry_at(&self, c: u32, look: &CoverLook<'_>) -> EntryGpu {
        match self.src[c as usize] {
            Src::Entry(n) => self.entry[n as usize],
            Src::Grown { inst, local, lap, level, span } => {
                let i = &look.instances[inst as usize];
                let FinePlace::Grown { root, quarter, plant, exponent, top, ref morph } = i.place else {
                    unreachable!("a grown candidate has a plant instance")
                };
                let (pos, axes, sway) = plant_frame(root, quarter, plant, exponent, top);
                let (dx, dz) = lap_shift(pos, look.period, look.wrap_z, look.laps[lap as usize]);
                let at = [pos[0] + dx, pos[1], pos[2] + dz];
                let lm = &look.models[i.model];
                let device = &look.gpu_models[i.model];
                let pal = device.palette as i32;
                let words = grown_words(morph, pal, lm.palette.len(), &look.timing);
                let debug = if look.debug { i32::from(level) + 1 } else { 0 };
                let lv = &device.levels[level as usize];
                let mut entry = entry_of(lm, level, at, axes, sway, -1, local, pal, debug, [0.0, 0.0, span[0], span[1]], words, lv.first);
                entry.face[1] = u32::from(lv.quads > 0 && morph.can_draw_quads(at));
                // Each level edge is at most 512 voxels. The cull reads the
                // full growth box from the resident row, including during fades.
                let [x, y, z] = lv.dims;
                entry.face[2] = x | (y << 10) | (z << 20);
                entry
            }
            Src::Cover { inst, local, lap, level, .. } => {
                let i = &look.instances[inst as usize];
                let FinePlace::Meadow { pos, still, .. } = i.place else { unreachable!("a cover candidate is a meadow instance's") };
                let (dx, dz) = lap_shift(pos, look.period, look.wrap_z, look.laps[lap as usize]);
                let model = &look.gpu_models[i.model];
                let face = model.levels[level as usize].first;
                cover_entry(&look.models[i.model], level, [pos[0] + dx, pos[1], pos[2] + dz], still, look.focal, local as i32,
                    model.palette as i32, look.debug, face, look.cover_far_px)
            }
        }
    }

    /// The draw key (model, level, layer B), ordered as the tuple, after every grown plant's
    /// ([`Self::pack_plant`]).
    fn pack((model, level, b): (usize, u8, bool)) -> u64 {
        Self::NOT_PLANT | (model as u64) << 9 | u64::from(level) << 1 | u64::from(b)
    }

    /// FINE-PLANTS-3: a grown plant's draw key (model, level), into the plant pass's layer:
    /// before every other key, so its entries come first ([`PLANT_ENTRIES`]).
    fn pack_plant(model: usize, level: u8) -> u64 {
        (model as u64) << 9 | u64::from(level) << 1
    }

    /// The key's (model, level, layer B); a grown plant's is in neither layer (B false).
    fn unpack(key: u64) -> (usize, u8, bool) {
        (((key & !Self::NOT_PLANT) >> 9) as usize, (key >> 1) as u8, key & 1 == 1)
    }

    /// FINE-PLANTS-3: whether the key is a grown plant's ([`Self::pack_plant`]).
    fn is_plant(key: u64) -> bool {
        key & Self::NOT_PLANT == 0
    }

    /// The bit every key but a grown plant's carries.
    const NOT_PLANT: u64 = 1 << 62;

    #[cfg_attr(not(test), allow(dead_code))]
    fn push(&mut self, key: (usize, u8, bool), entry: EntryGpu, dist: f32) {
        self.push_key(Self::pack(key), entry, dist);
    }

    /// A walk's own entry under a packed key ([`Self::pack`], [`Self::pack_plant`]).
    fn push_key(&mut self, key: u64, entry: EntryGpu, dist: f32) {
        self.key.push(key);
        self.src.push(Src::Entry(self.entry.len() as u32));
        self.entry.push(entry);
        self.dist.push(dist);
        self.plant.push(Self::NO_PLANT);
    }

    /// PLANT-CAP: a grown plant's entry ([`Self::pack_plant`]), of the plant in slot `plant`.
    fn push_plant(&mut self, key: u64, src: Src, dist: f32, plant: Option<u32>) {
        self.key.push(key);
        self.src.push(src);
        self.dist.push(dist);
        self.plant.push(plant.unwrap_or_else(|| {
            // Group both levels of a departing stand, even without a feed slot.
            let Src::Grown { inst, .. } = src else { unreachable!("a plant draw") };
            Self::DETACHED | inst
        }));
    }

    /// [`Self::order_plants_first`] with the plants' room the whole room.
    #[cfg_attr(not(test), allow(dead_code))]
    fn order(&self, max: usize, near: &mut Vec<(f32, u32)>, out: &mut Vec<(u64, u32)>) {
        self.order_plants_first(max, max, near, &mut Vec::new(), out, &mut Vec::new());
    }

    /// The candidates a frame draws, in draw order, into `out` as (key, candidate), sorted by
    /// key, equal keys in candidate order. `near` and `plants` are scratch.
    ///
    /// PLANT-CAP: **the grown plants first, whole and nearest first**: a plant (all of its
    /// candidates, every lap and level) is kept while its entries fit both `plant_room` (what
    /// the plant layer's samples can name) and `max`, plants taken by their nearest candidate,
    /// and one that does not fit is left out whole (its coarse cells draw it). Then the rest
    /// (animals, buildings, cover bricks) in the room left: past it the nearest
    /// (COVER-FAULTS: what is left out is the farthest, never whatever the list holds last;
    /// equal distances taken in candidate order). `sorting` is scratch too.
    fn order_plants_first(&self, max: usize, plant_room: usize, near: &mut Vec<(f32, u32)>, plants: &mut Vec<(f32, u32, u32)>, out: &mut Vec<(u64, u32)>, sorting: &mut Vec<(u64, u32)>) {
        out.clear();
        let plant_n = self.plant.iter().filter(|&&p| p != Self::NO_PLANT).count();
        let plant_room = plant_room.min(max);
        let mut kept_plants = plant_n;
        if plant_n > plant_room {
            // Each plant's candidates in a run, the runs nearest plant first.
            let mut nearest: FxHashMap<u32, f32> = FxHashMap::default();
            for (&p, &d) in self.plant.iter().zip(&self.dist).filter(|x| *x.0 != Self::NO_PLANT) {
                let e = nearest.entry(p).or_insert(d);
                *e = e.min(d);
            }
            plants.clear();
            plants.extend(self.plant.iter().enumerate().filter(|x| *x.1 != Self::NO_PLANT).map(|(i, &p)| (nearest[&p], p, i as u32)));
            plants.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            kept_plants = 0;
            let mut run = 0;
            while run < plants.len() {
                let p = plants[run].1;
                let end = run + plants[run..].iter().take_while(|x| x.1 == p).count();
                if kept_plants + (end - run) > plant_room {
                    break;
                }
                out.extend(plants[run..end].iter().map(|&(_, _, i)| (self.key[i as usize], i)));
                kept_plants += end - run;
                run = end;
            }
        } else {
            out.extend(self.plant.iter().enumerate().filter(|x| *x.1 != Self::NO_PLANT).map(|(i, _)| (self.key[i as usize], i as u32)));
        }
        let room = max - kept_plants;
        let others = self.key.len() - plant_n;
        if others > room {
            near.clear();
            near.extend(self.dist.iter().zip(&self.plant).enumerate().filter(|x| *x.1.1 == Self::NO_PLANT).map(|(i, (&d, _))| (d, i as u32)));
            if room > 0 {
                near.select_nth_unstable_by(room - 1, |a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            }
            near.truncate(room);
            out.extend(near.iter().map(|&(_, i)| (self.key[i as usize], i)));
        } else {
            out.extend(self.plant.iter().enumerate().filter(|x| *x.1 == Self::NO_PLANT).map(|(i, _)| (self.key[i as usize], i as u32)));
        }
        // FINE-ROWS: `out.sort_unstable()`'s order, by radix.
        radix::sort_pairs(out, sorting);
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

/// Three copies on a ring, nine on a torus, in lap order. Compare actual
/// distances at the seam, where rounding and the tie break can disagree.
fn plant_neighbours(base: [f32; 3], eye: [f32; 3], period: (f32, f32), wrap_z: bool)
    -> impl Iterator<Item = ((i32, i32), f32)>
{
    let kx = ((eye[0] - base[0]) / period.0).round() as i32;
    let kz = if wrap_z { ((eye[2] - base[2]) / period.1).round() as i32 } else { 0 };
    let dy = base[1] - eye[1];
    let range = i32::from(wrap_z);
    (-1..=1).flat_map(move |a| {
        let x = kx + a;
        let dx = base[0] + x as f32 * period.0 - eye[0];
        let xy = dx * dx + dy * dy;
        (-range..=range).map(move |b| {
            let z = kz + b;
            let dz = base[2] + z as f32 * period.1 - eye[2];
            ((x, z), xy + dz * dz)
        })
    })
}

/// NEAREST-COPY: **the copies of an instance at `pos` that may be its one fine copy**, each its
/// lap `(x, z)` round the ring (`period`: its width and depth; on z only where `wrap_z`; a lap
/// as [`copy_shifts`] has it) and its place: its copy nearest `eye`, first, then any other
/// whose distance from `eye` is within `hold` times the nearest's (`hold` 1: the nearest alone,
/// but for a tie).
pub fn plant_copy_band(pos: [f32; 3], eye: [f32; 3], period: (f32, f32), wrap_z: bool, hold: f32) -> impl Iterator<Item = ((i32, i32), [f32; 3])> {
    let [x0, z0] = base_shift(pos, period, wrap_z);
    let base = [pos[0] + x0, pos[1], pos[2] + z0];
    let mut near = [((0, 0), 0.0); 9];
    let mut n = 0;
    let mut nearest = f32::INFINITY;
    for (lap, d2) in plant_neighbours(base, eye, period, wrap_z) {
        nearest = nearest.min(d2);
        near[n] = (lap, d2);
        n += 1;
    }
    let limit = nearest * hold * hold;
    let mut kept = 0;
    for i in 0..n {
        if near[i].1 <= limit {
            near[kept] = near[i];
            kept += 1;
        }
    }
    near[..kept].sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    near.into_iter().take(kept)
        .map(move |((x, z), _)| ((x, z), [base[0] + x as f32 * period.0, base[1], base[2] + z as f32 * period.1]))
}

/// NEAREST-COPY: **a grown plant's fine copy** (the one lap it is drawn fine on): the copy it
/// was drawn on (`held`) while that stays within `hold` of the nearest's distance, else its
/// copy nearest `eye` ([`plant_copy_band`]), so a plant drawn fine past half a map does not
/// switch copies back and forth as the eye crosses the point halfway between them.
pub fn plant_copy(pos: [f32; 3], eye: [f32; 3], period: (f32, f32), wrap_z: bool, held: Option<(i32, i32)>, hold: f32) -> (i32, i32) {
    let [x0, z0] = base_shift(pos, period, wrap_z);
    plant_lap([pos[0] + x0, pos[1], pos[2] + z0], eye, period, wrap_z, held, hold)
}

/// A held copy nearest along each wrapped axis is already nearest in 3D.
/// Compare actual shifted coordinates as in plant_neighbours. Ties, crossings
/// and new plants take the full distance test below.
fn plant_lap(base: [f32; 3], eye: [f32; 3], period: (f32, f32), wrap_z: bool, held: Option<(i32, i32)>, hold: f32) -> (i32, i32) {
    let nearest = |k: usize, lap: i32, width: f32| {
        let gap = |l: f32| (base[k] + l * width - eye[k]).abs();
        let l = lap as f32;
        let d = gap(l);
        d < gap(l - 1.0) && d < gap(l + 1.0)
    };
    if let Some((x, z)) = held && hold >= 1.0 && nearest(0, x, period.0)
        && if wrap_z { nearest(2, z, period.1) } else { z == 0 }
    {
        return (x, z);
    }
    // The draw needs just the nearest and the held copy, not a sorted band.
    let mut neighbours = plant_neighbours(base, eye, period, wrap_z);
    let mut best = neighbours.next().expect("there is always a base lap");
    let mut previous = held.filter(|&h| h == best.0).map(|_| best);
    for (lap, d2) in neighbours {
        if d2 < best.1 { best = (lap, d2); }
        if Some(lap) == held { previous = Some((lap, d2)); }
    }
    match previous {
        Some((lap, d2)) if d2 <= best.1 * hold * hold => lap,
        _ => best.0,
    }
}

/// FINE-MOVE: the shift of the copy of `pos` on lap `(x, z)` (one of [`copy_shifts`]'s).
fn lap_shift(pos: [f32; 3], period: (f32, f32), wrap_z: bool, (x, z): (i32, i32)) -> (f32, f32) {
    let [x0, z0] = base_shift(pos, period, wrap_z);
    (x0 + x as f32 * period.0, z0 + z as f32 * period.1)
}

/// The layered levels' projection of `view`: the pixels a voxel spans times clip w (the same
/// at any depth, perspective or parallel), and the clip w a voxel of depth spans.
fn meadow_projection_of(view: &CoreView, lod_size: (u32, u32)) -> (f32, f32) {
    let probe = [0, 1, 2].map(|i| view.eye[i] + 8.0 * view.forward[i]);
    let focal = px_per_voxel(view, lod_size, probe) * transform(&view.view_proj, probe, 1.0)[3];
    let scale = (0..3).map(|i| view.view_proj[i][3].powi(2)).sum::<f32>().sqrt();
    (focal, scale)
}

/// FINE-MOVE: **the span of `new` to write over `held`** (what the device holds), as indices
/// `from..to`: from the first entry that differs to the last; past `held`'s end everything.
/// Entries compare by their bytes.
fn changed_span<T: bytemuck::Pod>(new: &[T], held: &[T]) -> (usize, usize) {
    let same = |a: &T, b: &T| bytemuck::bytes_of(a) == bytemuck::bytes_of(b);
    let from = new.iter().zip(held).take_while(|(a, b)| same(a, b)).count();
    let mut to = new.len();
    while to > from && to <= held.len() && same(&new[to - 1], &held[to - 1]) {
        to -= 1;
    }
    (from, to)
}

/// Every visible instance takes a pick. Only those drawn in the figure layers take
/// a row shared by A, B and LIVE, numbered from `base` (FINE-BOOKS C3: the part's first row).
/// Grown entries keep their pick ordinal for diagnostics (no shader reads it: a merged
/// frame's picks put the static list's first, so the ordinals hold there too).
fn record_pick(picks: &mut Vec<FinePick>, figs: &mut Vec<[u32; 12]>, base: u32, pick: FinePick, row: Option<[u32; 12]>) -> u32 {
    let ordinal = picks.len() as u32;
    picks.push(pick);
    if let Some(row) = row {
        let local = base + figs.len() as u32;
        figs.push(row);
        local
    } else {
        ordinal
    }
}

/// Figure record shared by the two figure layers (see [`FineFrame::figs`]).
fn figure_row(weight_b: f32, alpha: f32, frame_index: i32, layered: bool, highlight: f32) -> [u32; 12] {
    [0, 0, weight_b.to_bits(), alpha.clamp(0.0, 1.0).to_bits(), u32::MAX, u32::MAX,
        frame_index as u32, u32::from(layered), highlight.to_bits(), 0, 0, 0]
}

/// Plants and figures precede the meadow. Only a scene past the cap can
/// interleave them with patches when draw_order sorts by distance.
fn cover_start(order: &[usize], first: usize, room: usize) -> usize {
    if order.len() <= room { first } else {
        order.iter().position(|&i| i >= first).unwrap_or(order.len())
    }
}

/// Only the first `room` positions are sure to fit. A repeated key may
/// take its held lap from an earlier instance in this very walk.
fn plant_batch_len(start: usize, room: usize, history: &Histories) -> usize {
    let n = start.min(room);
    if n >= 8 * cover::CHUNK && history.by_key.len() == history.order.len() { n } else { 0 }
}

fn model_centre(pos: [f32; 3], axes: [[f32; 3]; 3], m: &Model) -> [f32; 3] {
    [0, 1, 2].map(|k| pos[k] + axes[0][k] * m.centre[0] + axes[1][k] * m.centre[1] + axes[2][k] * m.centre[2])
}

/// The sun's dither puts layer B first, then A's share of what remains.
fn shadow_span(layer_b: bool, fading: bool, weight_b: f32, share: f32) -> [f32; 2] {
    match (layer_b, fading) {
        (true, _) => [0.0, weight_b * share],
        (false, true) => [weight_b, weight_b + (1.0 - weight_b) * share],
        (false, false) => [0.0, share],
    }
}

/// A grown plant changes voxel by voxel. It has one model, a single
/// camera copy and at most two levels, even while handing over from coarse.
struct PlantCamera<'a> {
    planes: &'a GuardPlanes<'a>,
    size: (u32, u32),
    side: [f32; 3],
    eye: [f32; 3],
    period: (f32, f32),
    wrap_z: bool,
    laps: &'a [(i32, i32)],
    hold: f32,
    look: LodLook,
    level: Option<u8>,
    now: f64,
}

#[derive(Clone, Copy)]
struct PlantProjection {
    chosen: (i32, i32),
    lap: Option<u16>,
    at: [f32; 3],
    px: f32,
    ideal: f32,
    ndc: [f32; 2],
}

struct PlantView {
    lap: Option<u16>,
    at: [f32; 3],
    pick: FinePick,
    first: u8,
    second: Option<(u8, f32)>,
}

impl PlantCamera<'_> {
    fn measure_grown(&self, inst: &FineInstance, models: &[Model], history: &InstanceHistory) -> Option<PlantProjection> {
        let FinePlace::Grown { root, quarter, plant, exponent, top, .. } = inst.place else { return None };
        let model = models.get(inst.model)?;
        if model.levels.is_empty() { return None; }
        let (pos, axes, _) = plant_frame(root, quarter, plant, exponent, top);
        Some(self.measure(model, pos, model_centre(pos, axes, model), history.plant_lap))
    }

    fn measure(&self, model: &Model, pos: [f32; 3], centre: [f32; 3], held: Option<(i32, i32)>) -> PlantProjection {
        let [x0, z0] = base_shift(pos, self.period, self.wrap_z);
        let base = [pos[0] + x0, pos[1], pos[2] + z0];
        let chosen = plant_lap(base, self.eye, self.period, self.wrap_z, held, self.hold);
        let dx = x0 + chosen.0 as f32 * self.period.0;
        let dz = z0 + chosen.1 as f32 * self.period.1;
        let at = [pos[0] + dx, pos[1], pos[2] + dz];
        // Project the anchor once for both the level and the pick. A hidden
        // copy still advances its level clock and keeps its lap.
        let view = self.planes.view;
        let clip = transform(&view.view_proj, at, 1.0);
        let px = px_from_clip(view, self.size, at, self.side, clip);
        let ideal = ideal_level(px, model.finest, self.look.target_px);
        let ndc = if clip[3] > 1e-6 { [clip[0] / clip[3], clip[1] / clip[3]] } else { [f32::NAN; 2] };
        let lap = self.laps.iter().position(|&l| l == chosen).filter(|_| {
            let (x, y, z) = (centre[0] + dx, centre[1], centre[2] + dz);
            let r = model.radius + CULL_MARGIN;
            self.planes.in_view([x - r, y - r, z - r], [x + r, y + r, z + r])
        }).map(|i| i as u16);
        PlantProjection { chosen, lap, at, px, ideal, ndc }
    }

    fn advance(&self, inst: &FineInstance, model: &Model, history: &mut InstanceHistory, projection: PlantProjection) -> PlantView {
        let PlantProjection { chosen, lap, at, px, ideal, ndc } = projection;
        history.plant_lap = Some(chosen);
        let levels = model.levels.len().min(255) as u8;
        let (a, b) = match self.level {
            Some(l) => (l, None),
            None => history.step_level(ideal, levels, self.now, &self.look).draw(self.now, &self.look),
        };
        // A replacement model may have fewer levels than the one a fade left.
        let last = levels.saturating_sub(1);
        let first = a.min(last);
        let second = b.map(|(l, w)| (l.min(last), w));
        let pick = FinePick {
            key: inst.key, model: inst.model, level: second.map_or(first, |(l, _)| l), ideal, px, ndc,
        };
        PlantView { lap, at, pick, first, second }
    }

    fn project(&self, inst: &FineInstance, model: &Model, pos: [f32; 3], centre: [f32; 3], history: &mut InstanceHistory) -> PlantView {
        let projection = self.measure(model, pos, centre, history.plant_lap);
        self.advance(inst, model, history, projection)
    }
}

/// The squared distance from `eye` to `q` (a candidate's, for the cap's nearest).
fn eye_dist2(eye: [f32; 3], q: [f32; 3]) -> f32 {
    (0..3).map(|k| (q[k] - eye[k]).powi(2)).sum::<f32>()
}

/// A layered level's band by its voxel edge (fine, middle, coarse, far: the levels' debug colours).
fn band(size: f32) -> usize {
    if size < 0.25 { 0 } else if size < 0.5 { 1 } else if size < 1.0 { 2 } else { 3 }
}

/// FINE-MOVE: **a layered (cover) entry**: level `level` of `lm` at `at`, upright, its
/// distance blend over the bands ([`super::meadow::BANDS`]) at `focal` (px times clip w).
#[allow(clippy::too_many_arguments)]
fn cover_entry(lm: &Model, level: u8, at: [f32; 3], still: bool, focal: f32, local: i32, pal: i32, debug: bool, face: u32, cover_far_px: f32) -> EntryGpu {
    let lv = &lm.levels[level as usize];
    let v = |a: [f32; 3], w: f32| [a[0], a[1], a[2], w];
    EntryGpu {
        pos: v(at, lv.size),
        ax: [1.0, 0.0, 0.0, 0.0],
        ay: [0.0, 1.0, 0.0, 0.0],
        az: [0.0, 0.0, 1.0, 0.0],
        origin: v(lv.origin, lm.top),
        sway: [focal, f32::from(u8::from(still)), -2.0, cover_far_px],
        k: [-1, local, pal, if debug { band(lv.size) as i32 + 1 } else { 0 }],
        cast: super::meadow::BANDS,
        grown: [[0; 4]; GROWN_WORDS],
        face: [face, 0, 0, 0],
    }
}

/// FINE-SEAM: where the viewer sees an instance at `pos` drawn at `shifts` (x, z): the copy
/// with the most pixels a voxel, and those pixels; with no copy, `pos` itself.
fn seen_copy(view: &CoreView, size: (u32, u32), pos: [f32; 3], shifts: impl Iterator<Item = (f32, f32)>) -> ([f32; 3], f32) {
    let projection = VoxelProjection::new(view, size);
    shifts
        .map(|(dx, dz)| {
            let q = [pos[0] + dx, pos[1], pos[2] + dz];
            (q, projection.at(q))
        })
        .reduce(|best, c| if c.1 > best.1 { c } else { best })
        .unwrap_or_else(|| (pos, projection.at(pos)))
}

/// Pixels one world voxel spans at world point `p` across the view (perpendicular to its
/// forward direction): 0 behind the camera.
pub fn px_per_voxel(view: &CoreView, size: (u32, u32), p: [f32; 3]) -> f32 {
    VoxelProjection::new(view, size).at(p)
}

/// The side [`px_per_voxel`] measures a voxel along: the view's right, level.
fn view_side(view: &CoreView) -> [f32; 3] {
    unit(cross(view.forward, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0])
}

/// Measure many voxels in the same picture with one horizontal camera axis.
pub struct VoxelProjection<'a> {
    view: &'a CoreView,
    size: (u32, u32),
    side: [f32; 3],
}

impl<'a> VoxelProjection<'a> {
    pub fn new(view: &'a CoreView, size: (u32, u32)) -> Self {
        Self { view, size, side: view_side(view) }
    }

    /// Horizontal span in pixels, as in [`px_per_voxel`].
    pub fn at(&self, p: [f32; 3]) -> f32 {
        px_from_clip(self.view, self.size, p, self.side, transform(&self.view.view_proj, p, 1.0))
    }
}

fn px_from_clip(view: &CoreView, size: (u32, u32), p: [f32; 3], side: [f32; 3], a: [f32; 4]) -> f32 {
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
/// `None` with no room and the slots unchanged. `old`, the ranges the model it replaces holds, are
/// kept from their start when the new model fits them (the rest given back: a slot keeps only
/// what it holds, so one that once held a big change model never keeps its bytes from the next
/// model that fits in fewer), else given back first.
fn place(slots: &mut Slots, old: Option<(u32, u32, u32, u32)>, faces: u32, colours: u32) -> Option<(u32, u32, u32, u32)> {
    let (face_at, face_room, row_at, row_room) = old.unwrap_or_default();
    let first = if faces <= face_room {
        slots.give(face_at + faces, face_room - faces);
        face_at
    } else {
        slots.give(face_at, face_room);
        let Some(first) = slots.take(faces) else {
            slots.reclaim(face_at, face_room);
            return None;
        };
        first
    };
    let palette = if colours <= row_room {
        slots.give(PAL_ALIGN * (row_at + colours), PAL_ALIGN * (row_room - colours));
        row_at
    } else {
        slots.give(PAL_ALIGN * row_at, PAL_ALIGN * row_room);
        let Some(at) = slots.take_aligned(PAL_ALIGN * colours, PAL_ALIGN) else {
            // The new faces can overlap the old ones. Release them before restoring
            // both old ranges at the addresses the device still uses.
            slots.give(first, faces);
            slots.reclaim(face_at, face_room);
            slots.reclaim(PAL_ALIGN * row_at, PAL_ALIGN * row_room);
            return None;
        };
        at / PAL_ALIGN
    };
    Some((first, faces, palette, colours))
}

/// PIC-FINE: an arena of `slots` (`unit` bytes each) made to hold at least `need` free slots in
/// a row: its new size in bytes, half as large again (or larger, as `need` asks), the new slots
/// free; the caller's sink makes it on the device with the old one's bytes copied in
/// ([`FineSink::grow_arena`]). `None`: the device's limits (`most` slots) leave no room for it
/// (nothing changed).
///
/// Ordering: the copy is submitted at once, on the queue every write goes through. Writes made
/// into the old buffer before it (`Queue::write_buffer`, staged until a submission) go to the
/// device ahead of the first submission after them, whichever thread makes it, so ahead of the
/// copy; writes after it name the new buffer and reach the device after the copy's submission.
/// The old buffer lives until the device has finished the work naming it. Draws name the new
/// buffer from the next prepare on (the data group is keyed by the buffers it binds).
fn grow_arena(slots: &mut Slots, need: u32, unit: u64, most: u64) -> Option<u64> {
    let cap = u64::from(slots.cap());
    let want = (cap + cap / 2).max(cap + u64::from(need)).max(16);
    let cap_new = want.min(most);
    if cap_new < cap + u64::from(need) {
        return None;
    }
    slots.grow(cap_new as u32);
    Some(cap_new * unit)
}

/// PIC-FINE: a buffer of `n` indirect records.
fn indirect_args(gpu: &Gpu, n: u64) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core fine draws"),
        size: n * std::mem::size_of::<Args>() as u64,
        // HIDDEN-CULL: COPY_SRC so a test reads the records as listed beside the cull's.
        usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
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
    /// TRI-WHY: the module and its constants, for the census's pipelines (made when asked).
    module: wgpu::ShaderModule,
    constants: Vec<(String, f64)>,
}

/// All fine receivers (march, hardware and hybrid sun) use this same group.
/// Eight storage buffers at the vertex stage (HIDDEN-CULL: the cull's list at 8, COVER-CULL:
/// the kept instances' copy references), plus the
/// world's one and the camera's two.
pub(super) fn fine_data_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let mut data_entries: Vec<_> = (0..6).map(life::storage_entry).collect();
    data_entries.push(wgpu::BindGroupLayoutEntry {
        binding: 6,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    });
    let mut copies = life::storage_entry(7);
    copies.visibility = wgpu::ShaderStages::VERTEX;
    data_entries.push(copies);
    let mut refs = life::storage_entry(8);
    refs.visibility = wgpu::ShaderStages::VERTEX;
    data_entries.push(refs);
    life::layout(gpu, "core fine data", &data_entries)
}

impl FinePipelines {
    pub(super) fn build(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        spec_bits: [bool; shader::SPEC_IDS],
        wrap_z: bool,
    ) -> Result<Self> {
        use wgpu::TextureFormat as F;
        gpu.validated("core fine pipelines", || {
            let data_layout = fine_data_layout(gpu);
            let cam_layout = life::cam_layout(gpu);
            let images_layout = life::figure_images_layout(gpu);
            let source = fine_source()?;
            let owned = life::module_constants(&source, Specialization(spec_bits), wrap_z)?;
            let constants: Vec<_> = owned.iter().map(|(k, v)| (k.as_str(), *v)).collect();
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
                &life::figure_targets(),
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
                (&module, "rcFinePlantVert", &constants),
                (&module, "rcFinePlantVis", &constants),
                &[Some(wgpu::ColorTargetState { format: F::Rg32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                true,
                1,
            );
            Ok(Self { world_layout: world_layout.clone(), spec_bits, wrap_z, data_layout, pipeline, plant_pipeline, sun_pipeline, module: module.clone(), constants: owned.clone() })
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
    /// PLANT-CAP: the last prepared frame's copies in view of grown plant `slot` (its layer A
    /// candidate entries, before any cap); `None` where it had none.
    pub(super) fn plant_copies(&self, slot: u32) -> Option<u32> {
        self.books.plant_copies.copies(slot)
    }

    /// PLANT-CAP-2, diagnostics: the last prepared frame's plant draws, (model, level, faces an
    /// entry, entries).
    pub(super) fn plant_draws(&self) -> &[(usize, u8, u32, u32)] {
        &self.books.plant_draws
    }

    /// Upload the scene using the core's warmed pipelines.
    pub(super) fn new(gpu: &Gpu, pipes: &FinePipelines, mut scene: FineScene) -> Result<FinePass> {
        // FINE-DIRS: every level's faces by direction, whoever built them.
        scene.models.iter_mut().for_each(Model::sort_by_direction);
        let sun_uniform = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine sun frame"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let Uploaded { arena, skin: skin_buf, models, bytes: model_bytes, slots } = upload(gpu, &scene.models)?;
        let arena_bytes = arena.size() - u64::from(entry_slots()) * 8;
        let bones = storage(gpu, "core fine bones", MAX_FINE_BONES as u64 * 48);
        let still_tips = storage(gpu, "core fine still tips", 16);
        let quad_indices = quad_indices();
        let quads = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine quads"),
            size: (quad_indices.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&quads, 0, bytemuck::cast_slice(&quad_indices));
        let args = indirect_args(gpu, 1024);
        let dyn_args = indirect_args(gpu, DYN_ARGS_ROOM);
        let indirect = gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        let cover_data = resident::CoverData::new();
        let cover = storage(gpu, "core fine copies", cover_data.size());
        gpu.check_alive()?;
        let books = FineBooks::new(scene, models, slots, arena.size(), arena_most(gpu, 8), args.size() / std::mem::size_of::<Args>() as u64,
            model_bytes, cover_data);
        let mut pass = FinePass {
            pipeline: pipes.pipeline.clone(),
            plant_pipeline: pipes.plant_pipeline.clone(),
            sun_pipeline: pipes.sun_pipeline.clone(),
            data_layout: pipes.data_layout.clone(),
            dev: FineDevice { arena, bones, sun_uniform, cover, args, dyn_args },
            still_tips,
            skin: skin_buf,
            data_group: None,
            remap: storage(gpu, "core fine camera remap", 4 * max_entries() as u64),
            refs: storage(gpu, "core fine camera kept refs", 16 * max_entries() as u64),
            quads,
            indirect,
            shadow_plants: false,
            shadows: true,
            indexed: true,
            debug_levels: false,
            now: 0.0,
            stats: FineStats { model_bytes, arena_bytes, ..FineStats::default() },
            cpu: FineCpu::default(),
            picks: Vec::new(),
            live: None,
            style: FineStyle::Skin,
            live_handed: false,
            last: None,
            frames: [0; 2],
            cover_walk: true,
            tiles: true,
            dirs_cull: std::env::var_os("CUBARIUM_FINE_DIRS").is_none_or(|v| v != "off"),
            tile: MeadowGrid::TILE,
            appear_s: 0.0,
            cover_far_px: 0.0,
            record: std::env::var_os("CUBARIUM_FINE_BOOKS").is_some_and(|v| v == "record"),
            books,
            split: None,
            aside: None,
            census: false,
            census_src: census::CensusSource {
                world_layout: pipes.world_layout.clone(), data_layout: pipes.data_layout.clone(), module: pipes.module.clone(), constants: pipes.constants.clone(),
            },
            census_pipes: None,
            census_last: None,
            oracle_on: census::oracle_asked(),
            oracle: std::sync::Mutex::new(None),
            oracle_counts: census::OracleCounts::default(),
        };
        pass.set_split(std::env::var_os("CUBARIUM_FINE_BOOKS").is_some_and(|v| v == "split"));
        Ok(pass)
    }

    /// **FINE-BOOKS C3: the frame split into a static and a dynamic list** (`on`), or one
    /// whole list. The instances move to the books that build them (the animals' and the
    /// drone's levels and styles start afresh there); the pictures are the same.
    pub(super) fn set_split(&mut self, on: bool) {
        let (look, level) = (self.books.scene.look, self.books.scene.level);
        match (on, self.split.take()) {
            (true, None) => {
                let all = self.books.take_instances();
                let poses = std::mem::take(&mut self.books.poses);
                self.books.set_part(Part::Static);
                self.split = Some(Box::new(FineBooks::dynamic(&self.books)));
                self.set_instances(all, look, level);
                self.set_poses(poses);
            }
            (false, Some(dynamic)) => {
                let FineBooks { scene: FineScene { instances: mut all, .. }, poses, .. } = *dynamic;
                all.append(&mut self.books.take_instances());
                self.books.set_part(Part::Whole);
                self.books.set_instances(all, look, level);
                self.books.set_poses(poses);
            }
            (_, kept) => self.split = kept,
        }
    }

    /// FINE-BOOKS C3: the books that build the animals' list (the dynamic ones when split).
    fn figure_books(&self) -> &FineBooks {
        self.split.as_deref().unwrap_or(&self.books)
    }

    /// SENSOR-RECT: the fine models that may stand in for figure `id` this frame (its
    /// instance's model, and while a switch of model fades, the one it leaves), the joint and
    /// face bounds ([`super::vine_bounds::ModelBounds::fine`], made once and kept with the
    /// model) of the levels this frame's prep drew it at (the scene's forced level, else its
    /// level and, while a change of level fades, the one it leaves, each clamped to the model's
    /// levels as the draw clamps them; every level before the prep has kept a level for it),
    /// with the rows it is posed by: a posed instance's own, else
    /// `figure_rows` (the figure tile's bones) for a rigged model, else none (as baked).
    /// `None`: no fine instance follows `id`. `Some(false)`: one does whose bounds are not
    /// known here (LIVE, which voxelises the posed mesh afresh): the caller widens instead.
    pub(super) fn figure_bounds(&mut self, id: u64, figure_rows: Option<&[[[f32; 4]; 3]]>,
        mut each: impl FnMut(&super::vine_bounds::ModelBounds, Option<&[[[f32; 4]; 3]]>)) -> Option<bool> {
        let live = self.style != FineStyle::Skin || self.live.is_some();
        let books = self.split.as_deref_mut().unwrap_or(&mut self.books);
        let index = books.scene.instances.iter().position(|i| matches!(i.place, FinePlace::Figure { id: f, .. } if f == id))?;
        if live {
            return Some(false);
        }
        let inst = &books.scene.instances[index];
        let FinePlace::Figure { pose, .. } = inst.place else { return None };
        let swap = books.history.at(index).swap.unwrap_or_else(|| ModelSwap::new(inst.model));
        let models = [Some(inst.model), Some(swap.shown()), swap.leaving()];
        // The levels drawn (SENSOR-RECT-2: a coarser level's voxels and skin pad, 1.5 of its
        // voxels, made the rect 2x to 3x the drawn body's box). `None`: every level.
        let drawn = match (books.scene.level, books.history.at(index).level) {
            (Some(l), _) => Some([Some(l), None]),
            (None, Some(state)) => Some([Some(state.level()), state.leaving()]),
            (None, None) => None,
        };
        for (k, m) in models.into_iter().enumerate() {
            let Some(m) = m.filter(|&m| m < books.scene.models.len() && !models[..k].contains(&Some(m))) else { continue };
            let lm = &books.scene.models[m];
            let rows = match pose {
                Some((first, n)) => books.poses.get(first as usize..(first + n) as usize),
                None if lm.rigged => figure_rows,
                None => None,
            };
            let bounds = books.models[m].bounds.get_or_insert_with(Vec::new);
            if bounds.len() != lm.levels.len() {
                *bounds = lm.levels.iter().map(super::vine_bounds::ModelBounds::fine).collect();
            }
            let last = bounds.len().saturating_sub(1);
            for (l, b) in bounds.iter().enumerate() {
                if drawn.is_none_or(|d| d.iter().flatten().any(|&dl| usize::from(dl).min(last) == l)) {
                    each(b, rows);
                }
            }
        }
        Some(true)
    }

    /// FINE-PREP: the setters' changes over every books ([`PrepKey`]).
    fn inputs(&self) -> u64 {
        self.books.inputs.wrapping_add(self.split.as_ref().map_or(0, |d| d.inputs))
    }

    /// The model bytes and arena bytes of the books, into the stats.
    fn arena_stats(&mut self) {
        if self.aside.as_ref().is_some_and(|a| a.lent.is_some()) {
            return;
        }
        self.stats.model_bytes = self.books.model_bytes;
        self.stats.arena_bytes = self.books.arena_size - u64::from(entry_slots()) * 8;
    }

    /// **MODELS-WORLD: a new list of models** in place of the scene's, uploaded afresh, keeping
    /// the pipeline, the instances and every key's level, style and model over time (instances
    /// name models by index, so a list that keeps the old ones first keeps their pictures).
    pub(super) fn set_models(&mut self, gpu: &Gpu, models: Vec<Model>) -> Result<()> {
        self.set_models_with_room(gpu, models, 0)
    }

    /// [`Self::set_models`] with `room` bytes of faces to spare for [`Self::put_model`].
    pub(super) fn set_models_with_room(&mut self, gpu: &Gpu, mut models: Vec<Model>, room: u64) -> Result<()> {
        // FINE-ASIDE: the books home first; every list made before is void.
        if !self.aside_whole_set(gpu, models.len()) {
            return Ok(());
        }
        models.iter_mut().for_each(Model::sort_by_direction);
        let up = upload_with_room(gpu, &models, room)?;
        self.dev.arena = up.arena;
        self.skin = up.skin;
        self.books.set_models(models, up.models, up.slots, self.dev.arena.size(), up.bytes);
        if let Some(d) = &mut self.split {
            // A fresh arena holds none of the dynamic list's rows either.
            d.entry_buf.clear();
            d.mirror_models(&self.books);
        }
        self.arena_stats();
        Ok(())
    }

    /// The entries in draw order, expanded for comparisons with the general walk.
    #[cfg(test)]
    pub(super) fn entry_bytes(&self) -> Vec<u8> {
        let b = &self.books;
        if self.stats.entries == 0 { Vec::new() } else { b.cover_data.logical(&b.entry_buf.rows, &b.entry_buf.candles) }
    }

    /// FINE-PLANTS-6 (tests): `bytes` (whole entries) with the words that name arena slots
    /// zeroed: the palette's first row (`k.z`) and the level's first face (`face.x`). A model
    /// put into an arena lands wherever there is room, so a pass that put it names other slots
    /// than a fresh pass that packed it, drawing the same.
    #[cfg(test)]
    pub(super) fn addressless(bytes: &[u8]) -> Vec<u8> {
        let mut out = bytes.to_vec();
        let (k_z, face) = (std::mem::offset_of!(EntryGpu, k) + 8, std::mem::offset_of!(EntryGpu, face));
        for e in out.chunks_exact_mut(ENTRY_BYTES as usize) {
            e[k_z..k_z + 4].fill(0);
            e[face..face + 4].fill(0);
        }
        out
    }

    /// MOVE-TESTS: each device range and its expected bytes, including the resident levels.
    #[cfg(test)]
    pub(super) fn entries_on_device(&self) -> [(&wgpu::Buffer, u64, &[u8]); 4] {
        let b = &self.books;
        let [(a, copies), (c, patches)] = b.cover_data.uploads();
        [(&self.dev.arena, CANDLE_BYTES, bytemuck::cast_slice(&b.entry_buf.rows)),
            (&self.dev.arena, 0, bytemuck::cast_slice(&b.entry_buf.candles)),
            (&self.dev.cover, a, copies), (&self.dev.cover, c, patches)]
    }

    /// FINE-BOOKS C3 (tests): the dynamic list's copy references as last written, with its
    /// first entry row (`None`: one whole list).
    #[cfg(test)]
    pub(super) fn dynamic_copies(&self) -> Option<(Vec<u8>, usize)> {
        self.split.as_ref().map(|d| (d.cover_data.uploads()[0].1.to_vec(), d.part.rows().0))
    }

    /// HIDDEN-CULL (tests): the camera's indirect records as the books wrote them (the cull's
    /// source).
    #[cfg(test)]
    pub(super) fn camera_args(&self) -> &wgpu::Buffer {
        &self.dev.args
    }

    /// FINE-BOOKS (tests): the buffers the books write that can be read back (arena, copies,
    /// bones; the sun uniform and the indirect records cannot be copied from).
    #[cfg(test)]
    pub(super) fn written_buffers(&self) -> [&wgpu::Buffer; 3] {
        [&self.dev.arena, &self.dev.cover, &self.dev.bones]
    }

    /// FINE-MOVE: the presenter's helpers a frame's cover walk runs on (`None`: the calling
    /// thread alone). The frame is the same either way.
    pub(super) fn set_helpers(&mut self, pool: Option<Arc<rayon::ThreadPool>>) {
        if let Some(a) = &mut self.aside {
            // FINE-ASIDE: the books take them at home only (never on the lister).
            a.helpers.clone_from(&pool);
            if a.lent.is_some() {
                return;
            }
        }
        self.books.helpers = pool;
    }

    /// **DRONE-THIRD: palette rows `first..` of model `index` set to `colours`** in place (the
    /// drone's face image: its glass voxels name these rows). Only those rows' bytes go up; the
    /// model kept by the pass takes them too, so a whole list set again keeps them. `false`
    /// (nothing changed): no such model, or the rows pass its palette.
    pub(super) fn put_colours(&mut self, gpu: &Gpu, index: usize, first: usize, colours: &[fine::Colour]) -> bool {
        let mut sink = WriteNow { gpu, dev: &mut self.dev };
        // FINE-ASIDE: the static books may be on the lister: written where the dynamic books'
        // mirror places the model (the arena as the device holds it now; a grown or repacked
        // arena copies these rows with the rest).
        if self.aside.is_some()
            && let Some(d) = &mut self.split
        {
            return d.put_colours(&mut sink, index, first, colours);
        }
        let put = self.books.put_colours(&mut sink, index, first, colours);
        if let Some(d) = &mut self.split {
            d.mirror_models(&self.books);
        }
        put
    }

    /// **COVER-WIRE: model `index` replaced by `model`** (or `model` added when `index` is
    /// the count), written into the pass's buffers in place ([`FineBooks::put_model`]).
    pub(super) fn put_model(&mut self, gpu: &Gpu, index: usize, model: Model) -> Result<bool> {
        // FINE-ASIDE: put with the next static list (its writes ride with that list).
        if let Some(a) = &mut self.aside {
            return Ok(a.queue_put(index, model));
        }
        let put = if self.record {
            let mut rec = Record::default();
            let put = self.books.put_model(&mut rec, index, model)?;
            rec.apply(&mut WriteNow { gpu, dev: &mut self.dev });
            put
        } else {
            self.books.put_model(&mut WriteNow { gpu, dev: &mut self.dev }, index, model)?
        };
        if put {
            self.arena_stats();
            if let Some(d) = &mut self.split {
                d.mirror_models(&self.books);
            }
        }
        Ok(put)
    }

    /// The models drawn.
    pub(super) fn models(&self) -> &[Model] {
        // FINE-ASIDE: while the books are on the lister, the dynamic books' mirror (as of the
        // last list installed).
        match (&self.aside, &self.split) {
            (Some(a), Some(d)) if a.lent.is_some() => &d.scene.models,
            _ => &self.books.scene.models,
        }
    }

    /// FINE-ASIDE: how many models the pass holds or will once the puts asked are made.
    pub(super) fn model_count(&self) -> usize {
        match &self.aside {
            Some(a) => a.expected_models,
            None => self.books.models.len(),
        }
    }

    /// The instances and look drawn (FINE-BOOKS C3: split, the static books' alone).
    pub(super) fn instances(&self) -> (&[FineInstance], LodLook) {
        (&self.books.scene.instances, self.books.scene.look)
    }

    /// FINE-PLANTS: how a grown plant's voxels change ([`FinePlace::Grown`]).
    pub(super) fn set_plant_timing(&mut self, timing: PlantTiming) {
        if let Some(a) = &mut self.aside {
            a.pending.timing = Some(timing);
            return;
        }
        if self.books.plant_timing != timing {
            self.books.plant_timing = timing;
            self.books.inputs += 1;
        }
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
        match &mut self.split {
            // FINE-ASIDE: the static instances are the lister's step's; only the animals and
            // the drone are set here.
            Some(d) if self.aside.is_some() => {
                let dynamic = instances.into_iter().filter(|i| matches!(i.place, FinePlace::Figure { .. } | FinePlace::Posed { .. })).collect();
                d.set_instances(dynamic, look, level);
            }
            // FINE-BOOKS C3: the animals and the drone to the dynamic books, the rest kept.
            Some(d) => {
                let (dynamic, still): (Vec<FineInstance>, Vec<FineInstance>) = instances.into_iter()
                    .partition(|i| matches!(i.place, FinePlace::Figure { .. } | FinePlace::Posed { .. }));
                d.set_instances(dynamic, look, level);
                self.books.set_instances(still, look, level);
            }
            None => self.books.set_instances(instances, look, level),
        }
    }

    /// The skinning rows the posed instances name this frame ([`FinePlace::Posed`]).
    pub(super) fn set_poses(&mut self, rows: Vec<[[f32; 4]; 3]>) {
        match &mut self.split {
            Some(d) => d.set_poses(rows),
            None => self.books.set_poses(rows),
        }
    }

    /// RESOLVE-DEFAULT: whether anything this pass draws moves with its clock: a pose changed
    /// since the last ask, or the last frame had an instance mid-fade (a level, a model swap,
    /// a building appearing, a style). A pass with nothing of the kind draws the same
    /// picture at any clock, so its clock running is no life moving.
    pub(super) fn take_moved(&mut self) -> bool {
        let books = self.split.as_deref_mut().unwrap_or(&mut self.books);
        std::mem::take(&mut books.poses_moved) || self.stats.fading > 0 || self.stats.style_fading > 0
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
        self.books.inputs += u64::from(!self.live_handed || arm.is_some());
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
        self.books.scene.live.is_some() && self.live.is_none()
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

    /// The device bytes of the pass's models, full entries, resident patches,
    /// camera copies, bone rows, quad indices and source draw records.
    pub(super) fn buffer_bytes(&self) -> u64 {
        self.stats.model_bytes + u64::from(entry_slots()) * 8 + MAX_FINE_BONES as u64 * 48 + self.quads.size()
            + self.dev.cover.size() + self.dev.args.size() + self.live.as_ref().map_or(0, |l| l.bytes())
            + self.split.as_ref().map_or(0, |_| self.dev.dyn_args.size())
    }

    /// Forget every instance's level and style (the next frame picks afresh, with no fades).
    pub(super) fn forget_levels(&mut self) {
        match &mut self.aside {
            Some(a) => a.pending.forget = true,
            None => self.books.forget_levels(),
        }
        if let Some(d) = &mut self.split {
            d.forget_levels();
        }
    }

    /// The switches a frame is made with.
    fn switches(&self) -> Switches {
        Switches {
            shadows: self.shadows,
            shadow_plants: self.shadow_plants,
            indexed: self.indexed,
            indirect: self.indirect,
            debug_levels: self.debug_levels,
            tiles: self.tiles,
            dirs_cull: self.dirs_cull,
            cover_walk: self.cover_walk,
            tile: self.tile,
            appear_s: self.appear_s,
            cover_far_px: self.cover_far_px,
            style: self.style,
            live_handed: self.live_handed,
        }
    }

    /// Pick, cull and upload this frame's entries for `view`.
    /// `life_draw`: RF-LIFE's per-slot tips and travel bound when the plant
    /// pass draws the GPU expansion; a [`FinePlace::Plant`]'s plant is then its stand's slot,
    /// and its plant-pass cells are not left out (the expansion has no per-plant filter).
    /// `size` is the target the frame is drawn into (its screen tiles); `lod_size` the picture
    /// the levels are picked for (RESOLVE-LEVELS: the output picture, so a smaller render
    /// target under the temporal resolve changes sharpness, never which level is drawn).
    /// `centred`: the view without the temporal resolve's jitter (`view` itself without it):
    /// FINE-PREP: a frame is the last one again while the centred view is the same, whatever
    /// the jitter (its sub-pixel shift moves no pick; the screen tiles it marked are widened a
    /// pixel each way).
    pub(super) fn prepare(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, view: &CoreView, centred: &CoreView, size: (u32, u32), lod_size: (u32, u32), life_draw: Option<&LifeDraw>, raster: Option<&super::life::raster_sun::Frame>,
        mut tiles: Option<&mut super::layer_b::FigureTiles>) -> Result<FineFrame> {
        let prepare_at = std::time::Instant::now();
        // FINE-PREP: a frame made from what the last one was made from is that frame again,
        // while nothing fades (the clock moves nothing else), its entries, bones and draw
        // records still on the device: a still camera draws its cover at no cost, paused or
        // running. The cached map redraws the same casters until its projection or receiver
        // axes change. The uncached raster, LIVE jobs and a private plant list stay per-frame.
        let p = renderer.params();
        let life_tips = life_draw.map(|draw| &draw.slots);
        let camera_toward = Toward::camera(view);
        let sway_bound = life_draw.filter(|_| self.dirs_cull && self.books.has_plants && matches!(camera_toward, Toward::Eye(_)))
            .and_then(LifeDraw::sway_bound);
        let tips = life_tips
            .or_else(|| renderer.life_inputs().2.and_then(|p| p.core_buffers()).map(|(_, tips)| tips))
            .unwrap_or(&self.still_tips).clone();
        let own_plant_cells = self.books.has_plants && life_tips.is_none() && renderer.plant_drawn().is_some();
        // FINE-ASIDE: a frame with the static list made aside is never the last one again (its
        // books may be on the lister; its list is the newest the lister made).
        // TRI-WHY: a census picture makes its list afresh (the same list, kept with its census).
        // CULL-SIZE: so does a picture with the oracle armed (its list leaves entries out).
        let oracle = self.oracle_for(centred, size);
        let keeps = raster.is_none_or(|r| r.still_plants) && self.live.is_none() && !own_plant_cells && self.aside.is_none() && !self.census
            && oracle.is_none();
        let key = PrepKey {
            view: *centred,
            size,
            lod_size,
            world: (p.width, p.height, p.depth, p.wrap_z),
            inputs: self.inputs(),
            figures: self.figure_books().has_figures.then(|| (renderer.figures_version(), renderer.unposed_version())),
            sun: (raster.is_none() && self.shadows && (self.books.has_casters || self.split.as_ref().is_some_and(|d| d.has_casters)))
                .then(|| renderer.look().sun),
            map: raster.filter(|_| keeps).cloned(),
            tips: tips.clone(),
            sway_bound,
            marks: tiles.is_some(),
            switches: (
                [self.shadows, self.shadow_plants, self.indexed, self.indirect, self.debug_levels, self.tiles, self.dirs_cull],
                [self.tile.to_bits(), self.appear_s.to_bits(), self.cover_far_px.to_bits()],
                self.style,
                self.live_handed,
            ),
        };
        // FINE-HOLD (a timing probe): a held picture is the last frame again whatever changed.
        let held = super::fine_hold::held();
        if (keeps || held)
            && let Some((last, frame, needs)) = &self.last
            && (*last == key || held)
        {
            if let Some(mask) = tiles.as_deref_mut() {
                let jittered = view != centred;
                for &n in needs {
                    mask.add(match n {
                        super::layer_b::Need::Rect([x0, y0, x1, y1]) if jittered => super::layer_b::Need::Rect([
                            x0.saturating_sub(1), y0.saturating_sub(1), (x1 + 1).min(size.0), (y1 + 1).min(size.1),
                        ]),
                        n => n,
                    });
                }
            }
            let frame = frame.again();
            self.stats.upload_bytes = 0;
            self.frames[1] += 1;
            self.cpu = FineCpu { reused: true, prepare_ms: prepare_at.elapsed().as_secs_f64() * 1e3, ..FineCpu::default() };
            return Ok(frame);
        }
        // FINE-RIG Arm LIVE: kept while the pass lives once it is made. LIVE-WARM-2: with the arm
        // promised (`set_live_arm`: its pipelines compiled, its buffers made and the rig
        // uploaded on a warm-up thread), LIVE is asked only once it is here; until then the
        // rig's instances keep to SKIN. Without a promise (core tests) it is built the first
        // frame it is asked for (the style, or a switch still fading from it), as before.
        let mut live_build_ms = 0.0;
        let asked = crate::fine::style_to_show(self.style, true);
        if self.live.is_none()
            && !self.live_handed
            && let Some((rig, unit_m)) = self.figure_books().scene.live.as_ref().map(|src| (src.rig.clone(), src.unit_m))
            && self.figure_books().asks_live(asked, self.now)
        {
            let began = std::time::Instant::now();
            self.live = Some(super::fine_live::LivePass::new(gpu, renderer, rig, unit_m)?);
            live_build_ms = began.elapsed().as_secs_f64() * 1e3;
        }
        // FINE-ASIDE: LIVE's pass lent to the job (and back after it) so the pass can be lent
        // to its own aside path while the job borrows it.
        let live_pass = self.live.take();
        let mut lists = {
            let job = Job {
                view: *view,
                size,
                lod_size,
                world: World { width: p.width, height: p.height, depth: p.depth, wrap_z: p.wrap_z },
                now: self.now,
                sun: if raster.is_some() { renderer.world_sun() } else { renderer.look().sun },
                raster: raster.cloned(),
                marks: tiles.is_some(),
                life_tips: life_tips.is_some(),
                sway_bound,
                switches: self.switches(),
                began: prepare_at,
                picture: Picture { figures: renderer.life_inputs().0, unposed: renderer.unposed_figures(), live: live_pass.as_ref() },
                // FINE-BOOKS C4: today's lists are each picture's exact ones.
                guard: Guard::EXACT,
                epoch: 0,
                census: self.census,
                // CULL-SIZE: never while counting; only for the counted camera and size.
                oracle,
            };
            let aside = if self.aside.is_some() && self.split.is_some() {
                let sway = life_draw.and_then(LifeDraw::sway_bound);
                self.aside_lists(gpu, &job, centred, sway, matches!(camera_toward, Toward::Eye(_)))
            } else {
                None
            };
            if let Some(lists) = aside {
                lists
            } else if let Some(dynamic) = self.split.as_deref_mut() {
                // FINE-BOOKS C3: the static list recorded (P3's lister will build it), the
                // dynamic one written as it goes (P3's picture thread), the sun casts of both
                // laid out in one window, the static list installed before the dynamic one
                // writes, merged for the draw.
                // FINE-ASIDE: the sway bound as the static books now hold their plants (they may
                // have been on the lister when the picture began).
                let sway_bound = life_draw.filter(|_| self.dirs_cull && self.books.has_plants && matches!(camera_toward, Toward::Eye(_)))
                    .and_then(LifeDraw::sway_bound);
                let still = Job { picture: Picture::none(), raster: job.raster.clone(), sway_bound, oracle: job.oracle.clone(), ..job };
                let mut writes = Record::default();
                let walked = self.books.walk(&still, &mut writes);
                let animals = dynamic.walk(&job, &mut WriteNow { gpu, dev: &mut self.dev });
                let window = sun_window(&job, &[&walked, &animals]);
                let still = self.books.lay(&still, walked, window, &mut writes);
                let copies = self.dev.cover.clone();
                writes.apply(&mut WriteNow { gpu, dev: &mut self.dev });
                if self.dev.cover != copies {
                    // The copies were made afresh: the dynamic list's go up whole.
                    dynamic.cover_data.forget_held();
                }
                let animals = dynamic.lay(&job, animals, window, &mut WriteNow { gpu, dev: &mut self.dev });
                FineLists::merge(still, animals)
            } else if self.record {
                let update = self.books.record(&job);
                self.install(gpu, update)
            } else {
                self.books.build(&job, &mut WriteNow { gpu, dev: &mut self.dev })
            }
        };
        self.live = live_pass;
        if let Some(mask) = tiles.as_deref_mut() {
            lists.needs.iter().for_each(|&n| mask.add(n));
        }
        // COVER-GUARD: the layered cover blends its levels for this picture's camera, whatever
        // camera the drawn list was made for (the same value its own exact list's entries hold).
        let focal = meadow_projection_of(view, lod_size).0;
        let census_list = lists.census.take();
        self.oracle_drawn(&lists.stats);
        let finish_at = Instant::now();
        let frame = self.finish(gpu, renderer, lists, tips, life_tips.is_some(), key, keeps, prepare_at, live_build_ms, focal);
        // ASIDE-STALL: the finish's lap in the aside meter.
        self.aside_finished(finish_at.elapsed().as_secs_f64() * 1e3);
        // TRI-WHY: a census picture keeps its list's entries, measured with its own camera and
        // drawn size, and lends the frame the device counts its entries' samples go to.
        match (frame, census_list.filter(|_| self.census)) {
            (Ok(mut frame), Some(list)) => {
                let counts = self.census_pipes.clone().map(|p| Arc::new(census::CensusGpu::new(gpu, p, &list)));
                frame.census = counts.clone();
                self.census_last = Some(CensusLast { list: *list, view: *centred, size, gpu: counts });
                Ok(frame)
            }
            (frame, _) => frame,
        }
    }

    /// **TRI-WHY: lists made from now on carry a census** (`on`; a counted frame asked), its
    /// pipelines made the first time; off forgets the last census.
    pub(super) fn set_census(&mut self, gpu: &Gpu, on: bool) -> Result<()> {
        self.census = on;
        if !on {
            self.census_last = None;
            return Ok(());
        }
        if self.census_pipes.is_none() {
            self.census_pipes = Some(Arc::new(census::CensusPipes::build(gpu, &self.census_src)?));
        }
        Ok(())
    }

    /// **TRI-WHY: the last census picture's counts** (waits on the device for its shown
    /// samples); `None` without one.
    pub(super) fn census(&self, gpu: &Gpu) -> Result<Option<census::FineCensus>> {
        let Some(last) = &self.census_last else { return Ok(None) };
        let shown = match &last.gpu {
            Some(g) => {
                let (measured, per_pixel) = g.layers();
                if measured.contains(&true) {
                    Some((super::super::life_feed::read_words(gpu, &g.shown, u64::from(g.rows) * 4)?, measured, per_pixel))
                } else {
                    None
                }
            }
            None => None,
        };
        // CULL-SIZE: each row's cull-test bits, where the tests ran.
        let tests = match &last.gpu {
            Some(g) if g.tested.load(std::sync::atomic::Ordering::Acquire) != 0 => {
                Some((super::super::life_feed::read_words(gpu, &g.bits, u64::from(g.rows) * 4)?, g.tested.load(std::sync::atomic::Ordering::Acquire)))
            }
            _ => None,
        };
        let mut c = census::tally(&last.list, &last.view, last.size, shown.as_ref().map(|(w, m, p)| (w.as_slice(), *m, *p)),
            tests.as_ref().map(|(w, t)| (w.as_slice(), *t)));
        c.oracle = census::OracleCounts { on: self.oracle_on, ..self.oracle_counts };
        // CULL-SIZE: the oracle armed with this census's hidden entries.
        if self.oracle_on && let Some((words, measured, per_pixel)) = &shown {
            let oracle = census::Oracle::of(&last.list, last.view, last.size, words, *measured, *per_pixel);
            c.oracle.hidden = oracle.hidden();
            c.oracle.hidden_faces = oracle.hidden_faces();
            eprintln!("cubarium fine oracle: armed with {} hidden entries ({} faces) of {}", oracle.hidden(), oracle.hidden_faces(), last.list.entries.len());
            if let Ok(mut o) = self.oracle.lock() {
                *o = Some(Arc::new(oracle));
            }
        }
        Ok(Some(c))
    }

    /// **CULL-SIZE: the oracle on or off** (a test's switch; a probe's is
    /// `CUBARIUM_FINE_ORACLE=1`); off forgets the armed one.
    #[cfg(test)]
    pub(super) fn set_oracle(&mut self, on: bool) {
        self.oracle_on = on;
        if !on && let Ok(o) = self.oracle.get_mut() {
            *o = None;
        }
        self.oracle_counts = census::OracleCounts::default();
    }

    /// The armed oracle a list for `centred` at `size` takes (none while counting).
    fn oracle_for(&mut self, centred: &CoreView, size: (u32, u32)) -> Option<Arc<census::Oracle>> {
        if !self.oracle_on || self.census {
            return None;
        }
        self.oracle.get_mut().ok()?.clone().filter(|o| o.size == size && same_view(&o.view, centred))
    }

    /// What the oracle did in a list drawn (`stats`).
    fn oracle_drawn(&mut self, stats: &FineStats) {
        if !self.oracle_on {
            return;
        }
        let c = &mut self.oracle_counts;
        if stats.oracle_refused > 0 && c.refused == 0 {
            eprintln!("cubarium fine oracle: a list made while armed is not the list counted; that part draws whole");
        }
        c.refused += stats.oracle_refused;
        if stats.oracle_skipped > 0 {
            c.pictures += 1;
            c.skipped_last = stats.oracle_skipped;
        }
    }

    /// **FINE-BOOKS: one whole update applied**: its writes made on the device in the order
    /// they were recorded; its lists, for the frame.
    pub(super) fn install(&mut self, gpu: &Gpu, update: FineUpdate) -> FineLists {
        update.writes.apply(&mut WriteNow { gpu, dev: &mut self.dev });
        update.lists
    }

    /// **FINE-BOOKS: a built list made a frame** on the device: its data group, LIVE's voxels,
    /// the core's plant cells without the plants drawn fine, and the frame kept for the next
    /// picture made from the same ([`PrepKey`]).
    #[allow(clippy::too_many_arguments)]
    fn finish(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, mut lists: FineLists, tips: wgpu::Buffer, life_tips: bool, key: PrepKey, keeps: bool,
        prepare_at: Instant, live_build_ms: f64, focal: f32) -> Result<FineFrame> {
        let finish_at = Instant::now();
        let mut cpu = lists.cpu;
        cpu.live_build_ms = live_build_ms;
        // FINE-PLANTS-6: the arena as the faces (0), the entries' range (1) and the palette (2).
        let bound = [&self.dev.arena, &self.dev.arena, &self.dev.arena, &self.dev.bones, &tips, &self.skin, &self.dev.sun_uniform, &self.dev.cover, &self.refs];
        let group = match &self.data_group {
            Some((k, group)) if k.each_ref() == bound => group.clone(),
            _ => {
                let entries_range = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.dev.arena,
                    offset: CANDLE_BYTES,
                    size: std::num::NonZeroU64::new(max_entries() as u64 * ENTRY_BYTES),
                });
                let resources: Vec<_> = bound.iter().enumerate().map(|(i, b)| (i as u32, if i == 1 { entries_range.clone() } else { b.as_entire_binding() })).collect();
                let group = life::group(gpu, "core fine data", &self.data_layout, &resources);
                self.data_group = Some((bound.map(Clone::clone), group.clone()));
                group
            }
        };
        let live_at = Instant::now();
        cpu.stage_us[5] += (live_at - finish_at).as_micros() as u32;
        let live = match (self.live.as_mut(), lists.live.take()) {
            (Some(lp), Some(batch)) => Some(lp.finish(gpu, batch, std::mem::take(&mut lists.lap_shifts))?),
            _ => None,
        };
        cpu.live_finish_ms = live_at.elapsed().as_secs_f64() * 1e3;
        self.stats = lists.stats;
        let p = renderer.params();
        let (w, d) = (p.width, p.depth);
        let wf = w as f32;
        let hidden_plants = lists.hidden_plants;
        let mut plant_cell_bytes = 0;
        // NEAREST-COPY: the core's plant pass (no feed) draws a filtered copy of its cells
        // without the plants drawn fine on every copy, and leaves out of each lap's draws the
        // cells of the plants drawn fine on that lap's copy (`plant_cuts`).
        let mut plant_cuts: Vec<((i32, i32), Vec<std::ops::Range<u32>>)> = Vec::new();
        let plant_cells = match renderer.plant_drawn().filter(|_| !hidden_plants.is_empty() && !life_tips) {
            Some((list, _)) => {
                // The GPU feed takes the ordered list directly. Only the CPU cell path needs lookups.
                let everywhere: FxHashSet<u32> = hidden_plants.iter().filter(|h| h.at.is_none()).map(|h| h.slot).collect();
                let per_copy: FxHashMap<u32, HiddenPlant> = hidden_plants.iter().filter(|h| h.at.is_some()).map(|h| (h.slot, *h)).collect();
                let filtered: Option<Vec<[u32; 4]>> = (!everywhere.is_empty()).then(|| list.cells.iter().copied()
                    // Keep the same cell budget as the normal plant draw. This path has
                    // its own buffer; it must also respect the visibility key's bound.
                    .filter(|c| !everywhere.contains(&crate::plants::unpack_cell(*c).1))
                    .take(crate::plants::MAX_PLANT_CELLS).collect());
                if !per_copy.is_empty() {
                    let ring = [wf, if p.wrap_z { d as f32 } else { 0.0 }];
                    let drawn_cells = filtered.as_deref().unwrap_or(&list.cells);
                    let mut cuts: BTreeMap<(i32, i32), Vec<std::ops::Range<u32>>> = BTreeMap::new();
                    for (i, c) in drawn_cells.iter().enumerate() {
                        let (cell, slot, ..) = crate::plants::unpack_cell(*c);
                        if let Some(lap) = per_copy.get(&slot).and_then(|h| h.lap_of([cell[0], cell[2]], ring)) {
                            let i = i as u32;
                            let runs = cuts.entry(lap).or_default();
                            match runs.last_mut() {
                                Some(r) if r.end == i => r.end = i + 1,
                                _ => runs.push(i..i + 1),
                            }
                        }
                    }
                    plant_cuts = cuts.into_iter().collect();
                }
                filtered.map(|cells| {
                    let buffer = storage(gpu, "core plants without fine replacements", (cells.len() * 16) as u64);
                    if !cells.is_empty() { gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&cells)); }
                    plant_cell_bytes = std::mem::size_of_val(cells.as_slice()) as u64;
                    (buffer, cells.len() as u32)
                })
            }
            None => None,
        };
        let quads = self.indexed.then(|| self.quads.clone());
        let stage_at = Instant::now();
        cpu.stage_us[6] += (stage_at - live_at).as_micros() as u32;
        let indirect = lists.steps.map(|steps| (self.dev.args.clone(), steps));
        let sun = lists.sun.map(|s| Arc::new(SunFrame {
            pipeline: self.sun_pipeline.clone(), window: s.window, draws: s.draws, steps: s.steps, faces: s.faces,
        }));
        self.stats.upload_bytes += plant_cell_bytes;
        // The picks shown, the last ones' room handed back to the books.
        std::mem::swap(&mut self.picks, &mut lists.picks);
        self.books.spare_picks = lists.picks;
        let frame = FineFrame {
            copies: self.dev.cover.clone(),
            has_cover: lists.has_cover,
            casting_plants: lists.casting_plants, pipeline: self.pipeline.clone(), plant_pipeline: self.plant_pipeline.clone(), arena: self.dev.arena.clone(),
            handing: lists.handing, group, draws: Arc::new(lists.draws), quads, indirect, figs: Arc::new(lists.figs),
            more_figs: lists.more_figs.map(Arc::new), dyn_args: lists.merged.then(|| self.dev.dyn_args.clone()),
            hidden: lists.hidden.into(), layers: lists.layers, b_spheres: lists.b_spheres.into(), a_spheres: lists.a_spheres.into(),
            a_sphere_ends: lists.a_sphere_ends.into(), plant_cells, plant_cuts, hidden_plants, live, sun, focal, census: None,
            remap: self.remap.clone(), refs: self.refs.clone(), cull_rows: lists.cull_rows,
        };
        cpu.stage_us[7] += stage_at.elapsed().as_micros() as u32;
        cpu.prepare_ms = prepare_at.elapsed().as_secs_f64() * 1e3;
        self.cpu = cpu;
        self.frames[0] += 1;
        let settled = self.stats.fading == 0 && self.stats.style_fading == 0 && !lists.new_swap;
        self.last = ((keeps && settled) || super::fine_hold::on()).then(|| (key, frame.again(), lists.needs));
        Ok(frame)
    }
}

impl FineBooks {
    /// **FINE-BOOKS: one list for `job` with its device writes recorded** ([`Record`]): what
    /// [`FinePass::install`] makes the same device state from as [`Self::build`] into
    /// [`WriteNow`] does.
    pub(super) fn record(&mut self, job: &Job<'_>) -> FineUpdate {
        let mut writes = Record::default();
        let lists = self.build(job, &mut writes);
        FineUpdate { writes, lists }
    }

    /// **FINE-BOOKS: one list for `job`**: pick, cull and order this frame's entries, their
    /// device writes made through `sink` (the entries, copies, bones, sun uniform and indirect
    /// records), the books brought up to the job's clock.
    pub(super) fn build(&mut self, job: &Job<'_>, sink: &mut impl FineSink) -> FineLists {
        let walked = self.walk(job, sink);
        let window = sun_window(job, &[&walked]);
        self.lay(job, walked, window, sink)
    }

    /// **FINE-BOOKS C3: a list's walk**: pick, cull and order the books' entries for `job`'s
    /// camera into the part's regions ([`Part`]), its camera draws planned, its sun casts kept
    /// for the window ([`sun_window`]) that [`Self::lay`] lays them out in. Its device writes
    /// (the resident patches) go to `sink`.
    pub(super) fn walk(&mut self, job: &Job<'_>, sink: &mut impl FineSink) -> Walked {
        let prepare_at = job.began;
        let view = &job.view;
        let (size, lod_size) = (job.size, job.lod_size);
        let p = job.world;
        let sw = job.switches;
        let raster = job.raster.as_ref();
        // FINE-BOOKS C4: a static list is made for its guard round the camera ([`Guard`]); the
        // dynamic one for the picture's camera alone.
        let guard = if self.part == Part::Dynamic { Guard::EXACT } else { job.guard };
        let (camera_toward, dirs_cull) = match guard.toward(Toward::camera(view)) {
            Some(t) => (t, sw.dirs_cull),
            None => (Toward::camera(view), false),
        };
        let sway_bound = job.sway_bound;
        let live = job.picture.live;
        self.picks = std::mem::take(&mut self.spare_picks);
        let mut needs = Vec::new();
        let mut cpu = FineCpu::default();
        let mut stage_at = prepare_at;
        let mut stage = |cpu: &mut FineCpu, i: usize| {
            let t = std::time::Instant::now();
            cpu.stage_us[i] += (t - stage_at).as_micros() as u32;
            stage_at = t;
            t
        };
        let frame = job.picture.figures;
        let (w, h, d) = (p.width, p.height, p.depth);
        let wf = w as f32;
        let look = self.scene.look;
        let now = job.now;
        let by_id: FxHashMap<u64, usize> = frame.figures.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut hidden = vec![false; frame.figures.len()];
        // FINE-BOOKS C3: the figure rows, entry rows and copies this part may fill.
        let (fig_base, room) = self.part.figs();
        let fig_base = fig_base as u32;
        let (row_base, row_room) = self.part.rows();
        let laps = life::life_laps(view, (w, h, d), p.wrap_z, 48.0 + guard.lap_pad(view, (w, h, d), 48.0));
        // Each entry with its squared distance from the eye: past the entries' room the
        // nearest are kept ([`Cands::order`]). Each by (model, level, layer B), FINE-PLANTS-3: or
        // a grown plant's ([`Cands::pack_plant`]).
        let mut keyed = std::mem::take(&mut self.cands);
        keyed.clear();
        let mut plant_copies = std::mem::take(&mut self.plant_copies);
        plant_copies.clear();
        let mut handing: Vec<(u32, [f32; 2])> = Vec::new();
        let eye = [view.eye[0], view.eye[1], view.eye[2]];
        let mut bones: Vec<[[f32; 4]; 3]> = Vec::new();
        let mut figs: Vec<[u32; 12]> = Vec::new();
        let mut stats = FineStats { model_bytes: self.model_bytes, arena_bytes: self.arena_size - u64::from(entry_slots()) * 8, ..FineStats::default() };
        self.picks.clear();
        // FINE-RIG Arm LIVE: the arm the picture lends, made by the pass before the build
        // (LIVE-WARM-2: once it is handed, or the first frame asking for it without a promise).
        let live_model = self.scene.live.as_ref().map(|l| l.model);
        let live_ready = live.is_some() || !sw.live_handed;
        let asked = crate::fine::style_to_show(sw.style, live_ready);
        let mut live_batch = live.map(|l| l.batch());
        let lap_shifts: Vec<(f32, f32)> = laps.iter().map(|&(x, z)| (x as f32 * wf, z as f32 * d as f32)).collect();
        let mut live_rows_only = 0u32;
        // Instances gone from the scene (an animal that died) leave the level and style books
        // (PIC-FINE: only when the keys changed; entries are made only for the scene's keys).
        if std::mem::take(&mut self.keys_changed) {
            self.history.refresh(&self.scene.instances, |key| {
                self.styles.remove(&key);
                self.appeared.remove(&key);
            });
        }
        // NEAREST-COPY: a copy nearer than the held one by the levels' hysteresis takes over.
        let copy_hold = 2f32.powf(look.hysteresis.max(0.0));
        // FINE-PREP: a frame that met keys first is not kept: the next frame passes over their
        // cover bricks out of view by tile (the same frame, fewer tested; [`FineStats::passed`]).
        let mut new_swap = false;
        let mut lap_buf = std::mem::take(&mut self.lap_buf);
        let forgot = std::mem::take(&mut self.forgot);
        let mut b_spheres: Vec<([f32; 3], f32)> = Vec::new();
        let project_vine_bounds = super::super::mesh_core::masked_vines() && !super::super::mesh_core::geometry_vine_bounds();
        let mut a_sphere_ends = Vec::new();
        let mut a_spheres: Vec<([f32; 3], f32)> = Vec::new();
        // MODELS-SHADOW: the sun, and each casting layer's entry (one lap: the map's window
        // takes whole laps off), with its model's centre and radius for the window.
        let toward = job.sun;
        let sun_up = sw.shadows && toward[1] > 0.0;
        let (sa, sb) = if sun_up { (toward[0] / toward[1], toward[2] / toward[1]) } else { (0.0, 0.0) };
        let mut casts: Vec<((usize, u8), EntryGpu, [f32; 3], f32)> = Vec::new();
        let mut casters = 0u32;
        let timing = self.plant_timing;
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
        // PLANT-CAP-2: the plants keep their place in the room (their coarse cells stand in
        // only where they are not asked fine).
        let plants: Vec<bool> = if anchors.is_empty() {
            Vec::new()
        } else {
            self.scene.instances.iter().map(|inst| matches!(inst.place, FinePlace::Plant { .. } | FinePlace::Grown { .. })).collect()
        };
        let period = [Some(wf), p.wrap_z.then_some(d as f32)];
        let order = draw_order(self.scene.instances.len(), &anchors, &plants, eye, period, room);
        let mut grid = std::mem::take(&mut self.meadow_grid);
        let made_before = grid.made;
        grid.refresh(&self.scene.instances, &self.scene.models, (wf, d as f32), sw.tile, &mut self.grid_dirty);
        cpu.rows_made = (grid.made - made_before) as u32;
        let planes = GuardPlanes::new(view, guard);
        let tile_seen = grid.seen(&planes, &lap_shifts);
        let walk_at = stage(&mut cpu, 0);
        let side = view_side(view);
        // Each run of settled patches writes its own lists of laps, levels and
        // candidates. Only the ordered walk consumes them and changes histories.
        let (focal, depth_scale) = meadow_projection_of(view, lod_size);
        let mut chunks = std::mem::take(&mut self.cover_chunks);
        // Skip the no-op cover records for every instance before the meadow.
        let start = cover_start(&order, grid.first, room);
        let cover_order = &order[start..];
        let plant_camera = PlantCamera {
            planes: &planes, size: lod_size, side, eye, period: (wf, d as f32), wrap_z: p.wrap_z, laps: &laps,
            hold: copy_hold, look, level: self.scene.level, now,
        };
        let projections = &mut self.plant_projections;
        let batch = if self.has_plants && self.helpers.as_ref().is_some_and(|p| p.current_num_threads() > 1) {
            plant_batch_len(start, room, &self.history)
        } else { 0 };
        projections.resize(batch, None);
        chunks.resize_with(cover_order.len().div_ceil(cover::CHUNK), Default::default);
        let walk = cover::CoverWalk {
            instances: &self.scene.instances,
            models: &self.scene.models,
            grid: &grid,
            tile_seen: &tile_seen,
            tiles: sw.tiles,
            planes: &planes,
            size,
            lod_size,
            shifts: &lap_shifts,
            target_px: look.target_px,
            eye,
            focal,
            depth_scale,
            side,
            needs: job.marks,
            on: sw.cover_walk,
            cover_far_px: sw.cover_far_px,
        };
        // With unique keys (batch > 0) and no distance sort, the suffix
        // is in scene order. Snapshot just its settled flags alongside tree
        // projections so the caller can advance histories while helpers walk it.
        let overlap = self.helpers.as_deref().filter(|_| {
            batch > 0 && order.len() <= room && chunks.len() > 1 && walk.on
        });
        let flags = &mut self.cover_settled;
        {
            use rayon::prelude::*;
            let settled = |i| walk.settled(&self.history, i);
            let measure = |i: usize| plant_camera.measure_grown(&walk.instances[i], walk.models, self.history.at(i));
            let project = |out: &mut [Option<PlantProjection>]| {
                order[..out.len()].par_iter().zip(out).with_min_len(cover::CHUNK)
                    .for_each(|(&i, slot)| *slot = measure(i));
            };
            match &self.helpers {
                Some(pool) if overlap.is_some() => {
                    // Figures come first in the app. Take a share from the tree
                    // end on the caller, leaving both parallel walks in the pool.
                    let split = batch - batch / (pool.current_num_threads() + 1);
                    let (helpers, caller) = projections.split_at_mut(split);
                    pool.in_place_scope(|scope| {
                        scope.spawn(|_| walk.snapshot(&self.history, flags));
                        scope.spawn(|_| project(helpers));
                        for (&i, slot) in order[split..batch].iter().zip(caller) {
                            *slot = measure(i);
                        }
                    });
                }
                Some(pool) if chunks.len() > 1 || batch > 0 => pool.install(|| {
                    let mut cover = || walk.parallel(cover_order, &mut chunks, settled);
                    if batch == 0 {
                        cover();
                    } else {
                        rayon::join(cover, || project(projections));
                    }
                }),
                _ => cover_order.chunks(cover::CHUNK).zip(&mut chunks).for_each(|(o, c)| walk.run(o, c, settled)),
            }
        }
        // Does a caster outside the picture reach it on any lap? The raster
        // map does its own cull against the shadow window later.
        let shadow_visible = |pos: [f32; 3], centre: [f32; 3], r: f32| {
            if raster.is_some() { return true; }
            let [x, z] = base_shift(pos, (wf, d as f32), p.wrap_z);
            laps.iter().any(|&(lx, lz)| {
                let c = [centre[0] + x + lx as f32 * wf, centre[1], centre[2] + z + lz as f32 * d as f32];
                let drop = c[1] + r;
                let e = [c[0] - sa * drop, c[1] - drop, c[2] - sb * drop];
                let lo = [0, 1, 2].map(|k| c[k].min(e[k]) - r);
                let hi = [0, 1, 2].map(|k| c[k].max(e[k]) + r);
                planes.in_view(lo, hi)
            })
        };
        let projected_at = std::time::Instant::now();
        let mut cursor = (0usize, 0usize);
        let mut resolve = |range: std::ops::Range<usize>, chunks: &[cover::CoverChunk]| for at in range {
            let index = order[at];
            // The instance cap includes grown plants, even though they use no figure row.
            let full = self.picks.len() >= room;
            let out = if let Some(offset) = at.checked_sub(start) {
                let j = offset % cover::CHUNK;
                if j == 0 { cursor = (0, 0); }
                let out = chunks[offset / cover::CHUNK].out[j];
                cpu.cover_walked += u32::from(!matches!(out, cover::CoverOut::General));
                out
            } else {
                cover::CoverOut::General
            };
            match out {
                cover::CoverOut::General => {}
                cover::CoverOut::Passed => {
                    if full {
                        stats.dropped += 1;
                    }
                    stats.passed += 1;
                    continue;
                }
                cover::CoverOut::Hidden => {
                    if full {
                        stats.dropped += 1;
                    }
                    continue;
                }
                cover::CoverOut::Drawn { cands, spheres, bands, pick } => {
                    let chunk = &chunks[(at - start) / cover::CHUNK];
                    let (c0, s0) = cursor;
                    cursor = (cands as usize, spheres as usize);
                    if full {
                        stats.dropped += 1;
                        continue;
                    }
                    let row = figure_row(0.0, 1.0, -1, true, 0.0);
                    let local = record_pick(&mut self.picks, &mut figs, fig_base, pick, Some(row));
                    for &s in &chunk.spheres[s0..spheres as usize] {
                        a_spheres.push(s);
                        if project_vine_bounds { a_sphere_ends.push(a_spheres.len()); }
                    }
                    if job.marks {
                        for &n in &chunk.needs[s0..spheres as usize] {
                            needs.push(n);
                        }
                    }
                    for c in &chunk.cands[c0..cands as usize] {
                        keyed.push_cover(c.key, c.dist, Src::Cover { inst: index as u32, local, lap: c.lap, level: c.level, settled: true });
                    }
                    for (n, b) in bands.iter().enumerate() {
                        stats.per_level[n] += b;
                    }
                    continue;
                }
            }
            let inst = &self.scene.instances[index];
            let candidate = plant_copies.visit(&inst.place);
            let Some(current) = self.scene.models.get(inst.model) else { continue };
            // An unfilled slot is a placeholder. No camera or shadow draw
            // may index its level table or hide the corresponding coarse cells.
            if current.levels.is_empty() { continue; }
            // Past the cap a plant has no appearance or pose clock to advance.
            if full && matches!(inst.place, FinePlace::Grown { .. } | FinePlace::Plant { .. }) {
                stats.dropped += 1;
                continue;
            }
            let history = self.history.at_mut(index);
            if let FinePlace::Grown { root, quarter, plant, exponent, top, ref morph } = inst.place {
                new_swap |= history.swap.is_none();
                history.swap = Some(ModelSwap::new(inst.model));
                let (pos, axes, sway) = plant_frame(root, quarter, plant, exponent, top);
                let centre = model_centre(pos, axes, current);
                let PlantView { lap, at, pick, first, second } = match projections.get(at) {
                    Some(Some(projection)) => plant_camera.advance(inst, current, history, *projection),
                    _ => plant_camera.project(inst, current, pos, centre, history),
                };
                let alpha = morph.handover.clamp(0.0, 1.0);
                let weight_b = second.map_or(0.0, |(_, w)| w);
                let mut local = 0;
                if let Some(lap) = lap {
                    stats.per_level[(pick.level as usize).min(7)] += 1;
                    stats.fading += u32::from(second.is_some());
                    local = record_pick(&mut self.picks, &mut figs, fig_base, pick, None) as i32;
                    if alpha > 0.0 && alpha < 1.0 && let Some(slot) = plant && slot < (1 << 24) {
                        handing.push((handover_word(slot, alpha), [at[0], at[2]]));
                    }
                    // One anchor and distance for both levels. B takes the
                    // first part of the fine share, coarse fills the rest.
                    let dist = eye_dist2(eye, at);
                    let split = weight_b * alpha;
                    let mut emit = |level: u8, span: [f32; 2]| {
                        let src = Src::Grown { inst: index as u32, local, lap, level, span };
                        keyed.push_plant(Cands::pack_plant(inst.model, level), src, dist, plant);
                    };
                    if let Some(candidate) = candidate {
                        candidate.record([at[0], at[2]], alpha > split, &mut stats);
                        if alpha > split {
                            stats.plant_nearest_copy_faces += u64::from(self.models[inst.model].levels[first as usize].faces);
                        }
                    }
                    if alpha > split { emit(first, [split, alpha]); }
                    if split > 0.0 { emit(pick.level, [0.0, split]); }
                }
                if sun_up && sw.shadow_plants && alpha > 0.0 {
                    let device = &self.models[inst.model];
                    let radius = current.radius + if plant.is_some() { CULL_MARGIN } else { 1.0 };
                    let mut cast = |level: u8, span: [f32; 2]| {
                        if span[1] <= span[0] || current.levels.get(level as usize).is_none_or(|l| l.faces.is_empty()) {
                            return false;
                        }
                        let pal = device.palette as i32;
                        let words = grown_words(morph, pal, current.palette.len(), &timing);
                        let e = entry_of(current, level, pos, axes, sway, -1, local, pal, 0,
                            [0.0, 0.0, span[0], span[1]], words, device.levels[level as usize].first);
                        casts.push(((inst.model, level), e, centre, radius));
                        true
                    };
                    if lap.is_some() {
                        let mut any = cast(first, shadow_span(false, second.is_some(), weight_b, alpha));
                        if let Some((level, _)) = second {
                            any |= cast(level, shadow_span(true, true, weight_b, alpha));
                        }
                        casters += u32::from(any);
                    } else if (plant.is_none() || raster.is_some()) && shadow_visible(pos, centre, current.radius + CULL_MARGIN) {
                        // A hidden caster uses its ideal level, with no fade.
                        let level = LodState::new(pick.ideal, current.levels.len().min(255) as u8).level();
                        casters += u32::from(cast(level, [0.0, alpha]));
                    }
                }
                continue;
            }
            // PIC-FINE: a cover brick on a tile out of view, its model its own: out of view
            // (its swap already snapped to its model, so nothing of it changes).
            // FINE-PREP: on a tile in view, its model its own, it is tested on the tile's laps.
            let mut tile_laps = u64::MAX;
            if sw.tiles && let Some(tile) = grid.tile_of(index)
                && history.swap == Some(ModelSwap::new(inst.model))
            {
                tile_laps = tile_seen[tile as usize];
            }
            if tile_laps == 0 {
                if full {
                    stats.dropped += 1;
                }
                stats.passed += 1;
                continue;
            }
            let mut swap = history.swap
                .filter(|s| s.shown() < self.scene.models.len())
                .unwrap_or_else(|| ModelSwap::new(inst.model));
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
                        // PIC-COST: out of the picture (the presenter left it unposed), its level
                        // goes on from its place as an instance out of sight's does, so it comes
                        // back at the level it would have had.
                        if let Some(at) = job.picture.unposed_figure(id)
                            && self.scene.level.is_none()
                            && !swap.fading(now, &look)
                        {
                            let (_, px) = seen_copy(view, lod_size, at, copy_shifts(at, (wf, d as f32), p.wrap_z, &laps).map(|(_, dx, dz)| (dx, dz)));
                            history.step_level(ideal_level(px, model.finest, look.target_px), levels, now, &look);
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
                FinePlace::Grown { .. } => unreachable!("grown plants have their own camera walk"),
                FinePlace::Plant { root, quarter, plant, exponent, top } => {
                    let (pos, axes, sway) = plant_frame(root, quarter, plant, exponent, top);
                    (pos, axes, None, 1.0, 0.0, -1, sway)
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
            // The figure's colour row in each model that holds it.
            let metadata = |lm: &Model, device: &ModelGpu, level: u8| {
                let first = device.palette as i32;
                let pal = first + if (tint as usize) < lm.palette.len() { tint as i32 } else { 0 };
                (pal, [[0; 4]; GROWN_WORDS], device.levels[level as usize].first)
            };
            // MODELS-WORLD: a building eases in from the frame its key is first seen.
            let appear_w = if building {
                let since = *self.appeared.entry(inst.key).or_insert(if forgot { f64::NEG_INFINITY } else { now });
                appear(since, now, sw.appear_s)
            } else {
                1.0
            };
            let alpha = alpha * appear_w;
            // An instance still easing in keeps the frame from being kept, in view or not: its
            // shadow can fall in view while it stands outside it, and the ease must reach it.
            stats.fading += u32::from(appear_w < 1.0);
            if full {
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
            let world_of = |m: &Model| model_centre(pos, axes, m);
            let centre = world_of(model);
            let r = if shown == inst.model {
                model.radius
            } else {
                let arriving = &self.scene.models[inst.model];
                let to = world_of(arriving);
                model.radius.max(eye_dist2(to, centre).sqrt() + arriving.radius)
            } + CULL_MARGIN;
            let period = (wf, d as f32);
            // (lap index, shift x, shift z) of the laps in view.
            let in_laps = &mut lap_buf;
            in_laps.clear();
            let visible = |&(i, dx, dz): &(usize, f32, f32)| {
                if tile_laps >> i.min(63) & 1 == 0 { return false; }
                let (x, z) = (centre[0] + dx, centre[2] + dz);
                planes.in_view([x - r, centre[1] - r, z - r], [x + r, centre[1] + r, z + r])
            };
            in_laps.extend(copy_shifts(pos, period, p.wrap_z, &laps).filter(visible));
            let meadow_scale = |dx: f32, dz: f32| {
                let px = px_per_voxel(view, lod_size, [centre[0] + dx, centre[1], centre[2] + dz]);
                super::meadow::relief(px)
            };
            if matches!(inst.place, FinePlace::Meadow { layered: false, .. }) {
                // FINE-BOOKS C4: kept while a guard camera's relief can be more than none:
                // nearer by the guard's pad (zero exact), turned by its chord. Its relief, a
                // pick, stays the list camera's.
                in_laps.retain(|&(_, dx, dz)| {
                    let c = [centre[0] + dx, centre[1], centre[2] + dz];
                    let pad = planes.sphere_pad(c, r);
                    if pad == 0.0 {
                        return meadow_scale(dx, dz) > 0.0;
                    }
                    let depth = transform(&view.view_proj, c, 1.0)[3];
                    let near = (depth - pad * depth_scale).max(1e-5 * depth.abs().max(1.0));
                    let px = px_per_voxel(view, lod_size, c) * (depth / near).max(1.0) * (1.0 + 2.0 * guard.chord());
                    super::meadow::relief(px) > 0.0
                });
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
                None if style_fading || swap_fading => (history.level.unwrap_or_else(|| LodState::new(ideal, levels)).level(), None),
                None => history.step_level(ideal, levels, now, &look).draw(now, &look),
            };

            let casts_kind = sun_up && !matches!(inst.place, FinePlace::Meadow { .. }) && (sw.shadow_plants || !matches!(inst.place, FinePlace::Plant { .. }));
            // A dropped or unposed figure reached no model. Only assigning a
            // model for the first time keeps this frame out of the cache.
            new_swap |= history.swap.is_none();
            if in_laps.is_empty() {
                // MODELS-SHADOW: out of sight, a still model whose shadow reaches the view casts
                // at the level it would show (a rigged or swaying one casts once in sight).
                // The rasterised sun map culls casters by where their shadow can fall alone:
                // there an animal out of sight casts in its pose too, and its body cubes
                // (`hidden`) do not cast beside it.
                let still = bone_span.is_none() && posed.is_none() && sway[2] < 0.5;
                if casts_kind && (still || raster.is_some()) && alpha > 0.0 && shadow_visible(pos, centre, r) {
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
                        let (pal, words, face) = metadata(lm, &self.models[inst.model], level);
                        casts.push(((inst.model, level), entry_of(lm, level, pos, axes, sway, bone_base, 0, pal, 0, [0.0, 0.0, 0.0, alpha.clamp(0.0, 1.0)], words, face), c, r));
                        casters += 1;
                        if raster.is_some() && frame_index >= 0 {
                            hidden[frame_index as usize] = true;
                        }
                    }
                }
                // Out of sight it takes the style and the model asked for at once.
                if let Some(mut s) = style {
                    s.snap(asked);
                    self.styles.insert(inst.key, s);
                }
                history.swap = Some(ModelSwap::new(inst.model));
                continue;
            }
            if let Some(s) = &mut style {
                s.update(asked, b.is_some(), now, &look);
                self.styles.insert(inst.key, *s);
            }
            if !style.is_some_and(|s| s.fading(now, &look)) {
                swap.update(inst.model, b.is_some(), now, &look);
            }
            history.swap = Some(swap);
            // Each layer's model, level and style: a switch of style draws the style it leaves
            // into layer A and the one it reaches into B, at the held level; a switch of model,
            // the model it leaves and the one it reaches; else a change of level, in the style
            // shown. A LIVE layer needs the arm (built above whenever one can be asked for).
            let (style_a, style_b) = style.map_or((FineStyle::Skin, None), |s| s.draw(now, &look));
            let (model_a, model_b) = swap.draw(now, &look);
            let clamp = |m: usize, l: u8| l.min((self.scene.models[m].levels.len().min(255) as u8).saturating_sub(1));
            let available = |s| if live_batch.is_some() { s } else { FineStyle::Skin };
            let first = (model_a, clamp(model_a, a), false, available(style_a));
            let (second, weight_b) = match (style_b, model_b, b) {
                (Some((sb, w)), _, _) => (Some((model_a, first.1, true, available(sb))), w),
                (None, Some((mb, w)), _) => (Some((mb, clamp(mb, a), true, first.3)), w),
                (None, None, Some((lb, w))) => (Some((model_a, clamp(model_a, lb), true, first.3)), w),
                (None, None, None) => (None, 0.0),
            };
            let picked_level = second.unwrap_or(first).1;
            if frame_index >= 0 { hidden[frame_index as usize] = true; }
            if !layered {
                stats.per_level[(picked_level as usize).min(7)] += 1;
            }
            let ndc = transform(&view.view_proj, seen_at, 1.0);
            let pick = FinePick {
                key: inst.key, model: model_a, level: picked_level, ideal, px: anchor_px,
                ndc: if ndc[3] > 1e-6 { [ndc[0] / ndc[3], ndc[1] / ndc[3]] } else { [f32::NAN; 2] },
            };
            stats.fading += u32::from(second.is_some() || appear_w < 1.0);
            stats.style_fading += u32::from(style_b.is_some());
            let row = figure_row(weight_b, alpha, frame_index, layered, highlight);
            let local = record_pick(&mut self.picks, &mut figs, fig_base, pick, Some(row)) as i32;
            let pair = [first, second.unwrap_or(first)];
            let layers = &pair[..1 + usize::from(second.is_some())];
            let drawn_skin = layers.iter().any(|l| l.3 == FineStyle::Skin);
            let drawn_live = layers.iter().any(|l| l.3 == FineStyle::Live);
            stats.live += u32::from(drawn_live);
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
                && let (Some(batch), Some(lp)) = (live_batch.as_mut(), live)
            {
                let pose = posed.and_then(|(first, n)| self.poses.get(first as usize..(first + n) as usize));
                if let Some(first) = batch.rows(pose.unwrap_or(&[]), lp.rig.bones.len()) {
                    if pose.is_some() && bone_base < 0 {
                        live_rows_only += lp.rig.bones.len() as u32;
                    }
                    let mask = in_laps.iter().filter(|l| l.0 < 31).fold(0u32, |m, l| m | 1 << l.0);
                    let [shift0, shift_z] = base_shift(pos, period, p.wrap_z);
                    let place = crate::fine_live::Place { pos: [pos[0] + shift0, pos[1], pos[2] + shift_z], axes };
                    for &(m, level, layer_b, st) in layers.iter() {
                        if st == FineStyle::Live {
                            if lp.job(batch, first, &place, self.scene.models[m].levels[level as usize].size, layer_b, mask, local as u32) {
                                // The lattice bounds every face LIVE can emit, after posing
                                // and rounding. Its origin already includes the base lap.
                                let made = batch.jobs.last().unwrap();
                                let half = [0, 1, 2].map(|k| made.dims[k] as f32 * made.origin[3] * 0.5);
                                let c = [0, 1, 2].map(|k| made.origin[k] + half[k]);
                                let r = half.iter().map(|v| v * v).sum::<f32>().sqrt();
                                for &(i, _, _) in in_laps.iter().filter(|l| l.0 < 31) {
                                    let (dx, dz) = lap_shifts[i];
                                    let centre = [c[0] + dx, c[1], c[2] + dz];
                                    if job.marks {
                                        let mut cover = super::layer_b::Cover::new(size);
                                        cover.box_bounds(view, [0,1,2].map(|k| centre[k] - half[k]),
                                            [0,1,2].map(|k| centre[k] + half[k]));
                                        needs.push(cover.need());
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
            // A's SKIN bounds follow the actual uploaded pose, including skinned faces'
            // maximum widening; swaying plants use the full-screen fallback.
            let ma = &self.scene.models[model_a];
            if let Some(edge) = layers.iter().filter(|l| !l.2 && l.3 == FineStyle::Skin)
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
            if let Some(&(mb, _, _, _)) = layers.iter().find(|l| l.2) {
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
                    let span = shadow_span(layer_b, layers.len() > 1, weight_b, a_share);
                    if span[1] <= span[0] {
                        continue;
                    }
                    // Its own model's sphere: a switch's arriving model joins the window only
                    // once it draws a share.
                    let r = lm.radius + if bone_span.is_some() || posed.is_some() || sway[2] > 0.5 { CULL_MARGIN } else { 1.0 };
                    let (pal, words, face) = metadata(lm, &self.models[m], level);
                    casts.push(((m, level), entry_of(lm, level, pos, axes, sway, bone_base, local, pal, 0, [0.0, 0.0, span[0], span[1]], words, face), world_of(lm), r));
                    cast_any = true;
                }
                casters += u32::from(cast_any);
            }
            if job.marks {
                if sway[2] > 0.5 {
                    needs.push(super::layer_b::Need::Full);
                } else if layered {
                    // The layered draw below takes the current patch, including
                    // during a model switch or on a lap outside the tile grid.
                    let shape = cover::project_patch(view, current);
                    for &(_, dx, dz) in in_laps.iter() {
                        let need = shape.screen(view, size, [pos[0] + dx, pos[1], pos[2] + dz]);
                        needs.push(need);
                    }
                } else {
                    for &(m, level, _, _) in layers.iter().filter(|l| l.3 == FineStyle::Skin) {
                        let bounds = self.models[m].bounds.get_or_insert_with(|| model_bounds(&self.scene.models[m]));
                        let shape = bounds[level as usize].project(view, axes, bones.get(bone_base as usize..), 0.0);
                        for &(_, dx, dz) in in_laps.iter() {
                            let need = shape.screen(view, size, [pos[0] + dx, pos[1], pos[2] + dz]);
                            needs.push(need);
                        }
                    }
                }
            }
            for &(lap, dx, dz) in in_laps.iter() {
                if layered {
                    let p = [centre[0]+dx, centre[1], centre[2]+dz];
                    let depth = transform(&view.view_proj, p, 1.0)[3];
                    // For either an orthographic or perspective view px * clip.w is constant.
                    // FINE-BOOKS C4: every depth a guard camera can see it at (zero exact).
                    let pad = planes.sphere_pad(p, r);
                    let span = if pad == 0.0 { r * depth_scale } else { (r + pad) * depth_scale };
                    let min_px = focal / (depth + span).max(1e-5);
                    let max_px = focal / (depth - span).max(1e-5);
                    let model = &self.scene.models[inst.model];
                    // FINE-MOVE: its entries made once the cap has kept them ([`Cands::entry_at`]).
                    for (level, lv) in model.levels.iter().enumerate() {
                        if !super::meadow::visible_with_far(lv.size, min_px, max_px, sw.cover_far_px) { continue; }
                        stats.per_level[band(lv.size)] += 1;
                        keyed.push_cover(Cands::pack((inst.model, level as u8, false)), eye_dist2(eye, p),
                            Src::Cover { inst: index as u32, local: local as u32, lap: lap as u16, level: level as u8, settled: false });
                    }
                    continue;
                }
                let mut sway = sway;
                if matches!(inst.place, FinePlace::Meadow { layered: false, .. }) { sway[0] = meadow_scale(dx, dz); }
                for &(m, level, layer_b, _) in layers.iter().filter(|l| l.3 == FineStyle::Skin) {
                    let lm = &self.scene.models[m];
                    let at = [pos[0] + dx, pos[1], pos[2] + dz];
                    let dist = eye_dist2(eye, at);
                    let (pal, words, face) = metadata(lm, &self.models[m], level);
                    let debug = if sw.debug_levels { i32::from(level) + 1 } else { 0 };
                    let mut entry = entry_of(lm, level, at, axes, sway, bone_base, local, pal, debug, [0.0; 4], words, face);
                    // SENSOR: an animal's entry (one following a figure), whose fragments the
                    // sensor view keeps (`rcore_fine.wgsl`'s `fineVisibility`).
                    entry.face[3] = u32::from(frame_index >= 0);
                    // HIDDEN-CULL: the sphere it was tested in view by, on this lap, for the card.
                    entry_sphere(&mut entry, [centre[0] + dx, centre[1], centre[2] + dz], r, axes);
                    keyed.push_key(Cands::pack((m, level, layer_b)), entry, dist);
                }
            }
        };
        let mut cover_times = [projected_at; 2];
        let (resolved_at, cover_at) = if let Some(pool) = overlap {
            let end = pool.in_place_scope(|scope| {
                scope.spawn(|_| {
                    let start = Instant::now();
                    walk.parallel(cover_order, &mut chunks, |i| flags[i - grid.first]);
                    cover_times = [start, Instant::now()];
                });
                resolve(0..start, &[]);
                std::time::Instant::now()
            });
            (end, std::time::Instant::now())
        } else {
            resolve(0..start, &[]);
            let end = std::time::Instant::now();
            (end, end)
        };
        resolve(start..order.len(), &chunks);
        stats.instances = self.picks.len() as u32;
        self.lap_buf = lap_buf;
        self.cover_chunks = chunks;
        let walked_at = stage(&mut cpu, 1);
        let projection = projected_at - walk_at;
        let wait = cover_at - resolved_at;
        let [start, end] = cover_times;
        cpu.fine_helper_us[..4].copy_from_slice(&[projection, wait, start - projected_at, end - start]
            .map(|d| d.as_micros() as u32));
        let helper_time = projection + wait;
        cpu.walk_us = [helper_time, resolved_at - projected_at, walked_at - cover_at]
            .map(|d| d.as_micros() as u32);
        // FINE-PREP: the nearest entries past the room, by key, as (key, candidate) pairs; the
        // entries are not expanded until we know which copies survive.
        let mut order = std::mem::take(&mut self.order_buf);
        stats.candidates = keyed.key.len() as u32;
        let mut plant_buf = Vec::new();
        keyed.order_plants_first(row_room, PLANT_ENTRIES as usize, &mut self.near_buf, &mut plant_buf, &mut order, &mut self.sort_buf);
        // FINE-BOOKS C4: past a cap the nearest are kept, so a list cut by one holds nothing
        // for another camera ([`Fit::capped`]).
        let capped = order.len() < keyed.key.len() || stats.dropped > 0;
        let rows_at = stage(&mut cpu, 2);
        let entries = &mut self.entry_buf;
        // Admission and draw order stay logical. A plant sample names the
        // physical row, always inside the same 14-bit prefix.
        let look = CoverLook {
            instances: &self.scene.instances,
            models: &self.scene.models,
            gpu_models: &self.models,
            laps: &laps,
            period: (wf, d as f32),
            wrap_z: p.wrap_z,
            focal,
            debug: sw.debug_levels,
            cover_far_px: sw.cover_far_px,
            timing,
        };
        if super::figure_why::FigureWhy::get() != super::figure_why::FigureWhy::StillUploads {
            stats.upload_bytes += self.cover_data.refresh(sink, &grid, &look);
        }
        let plants = order.partition_point(|&(key, _)| Cands::is_plant(key)).min(PLANT_ENTRIES as usize);
        // CULL-SIZE: the oracle's rows to leave out of the camera's draws, when this part is
        // the list counted ([`census::Oracle::skips`]); none for every other list.
        let oracle_skip = job.oracle.as_ref().and_then(|o| {
            let skip = o.skips(row_base, row_room, order.len(), |i| {
                let (key, c) = order[i];
                let (model, level, b) = Cands::unpack(key);
                let m = look.models.get(model)?;
                let layer = if Cands::is_plant(key) { 2 } else { u8::from(b) };
                Some((model as u32, level, layer, census::placed(&keyed, c, &look, m).0))
            });
            stats.oracle_refused += u32::from(skip.is_none());
            skip
        });
        stats.oracle_skipped = oracle_skip.as_ref().map_or(0, |s| s.iter().filter(|&&h| h).count() as u32);
        let skip = oracle_skip.as_deref();
        self.cover_data.begin(&look, entries, plants);
        let patches_at = Instant::now();
        for &(_, c) in &order[plants..] {
            self.cover_data.push(keyed.src[c as usize], grid.first, &lap_shifts, entries, || keyed.entry_at(c, &look));
        }
        let copies_at = std::time::Instant::now();
        let cover_count = order.len() - entries.len();
        // Count and mark the selected plants before splitting runs by facing.
        // A plant beyond either cap, or with no faces, keeps its coarse cells.
        // Turning the camera away from some faces does not expose those cells.
        let selected = |d: &Draw| {
            stats.plant_entries += d.count;
            for &(_, c) in &order[d.first as usize..(d.first + d.count) as usize] {
                if let Some(p) = keyed.plant_of(c) {
                    stats.plants_drawn += u32::from(plant_copies.mark_drawn(p));
                }
            }
        };
        let args = &mut self.arg_buf;
        args.clear();
        // The half and split probes replay the original faces directly.
        let probe = super::figure_why::FigureWhy::get().fine_faces(2) != [Some(0..2), None];
        self.plant_draws.clear();
        let visible = |d: &Draw| {
            stats.plant_faces += u64::from(d.faces) * u64::from(d.count);
            let (m, level, _) = Cands::unpack(order[d.first as usize].0);
            self.plant_draws.push((m, level, d.faces, d.count));
        };
        // One existing presenter helper is worth waking only for two substantial lists.
        let helper = self.helpers.as_deref().filter(|p| {
            plants.min(order.len() - plants) >= 4096 && p.current_num_threads() > 1
        });
        // Lend only the completed suffix to the helper while the caller
        // fills and records the trees. Neither list grows until the sun pass.
        let mut rows = std::mem::take(&mut entries.rows);
        let (plant_rows, other_rows) = rows.split_at_mut(plants);
        let (plant_refs, other_dirs) = self.cover_data.split(plants, camera_toward, other_rows);
        let mut plant_time = std::time::Duration::ZERO;
        let trees = |plan: &mut CameraPlan, args: &mut Vec<Args>| {
            let start = Instant::now();
            entries.plants(&order[..plants], &keyed, &look, plant_rows, plant_refs, &mut cpu);
            plant_time = start.elapsed();
            let dirs = dirs_cull.then(|| |i: usize, dims| {
                entries.plant_dirs(plant_refs[i], plant_rows, dims, camera_toward, sway_bound)
            });
            // CULL-SIZE: the oracle's rows left out after the plants are marked drawn (their
            // coarse cells stay left out, as in the counted picture).
            let groups = SkipRows::new(camera_draws(&order[..plants], &self.models, PLANT_ENTRIES, |i| {
                plant_refs[i].plant_quads(plant_rows)
            }).inspect(selected), skip);
            plan.record(groups, dirs.as_ref(), args, visible);
        };
        // TRI-WHY: a census keeps every draw as a direct one too (its own camera draws them).
        let (plan, camera_us) = CameraPlan::new(sw.indexed && sw.indirect, probe || job.census)
            .skin_records(crate::wgpu_backend::life_feed::entry_cull_on())
            .camera(&order, plants, &self.models, dirs_cull.then_some(other_dirs), args, &mut self.layer_args, helper, trees, skip);
        entries.rows = rows;
        cpu.fine_helper_us[4..].copy_from_slice(&camera_us);
        stats.draws = plan.draws;
        stats.faces = plan.faces;
        stats.faces_whole = plan.whole;
        let CameraPlan { direct: mut draws, steps, layers, .. } = plan;
        // TRI-WHY: the census of the drawn entries, for a census job alone.
        let census = job.census.then(|| Box::new(census::census_of(&draws, &order, &keyed, &look, row_base as u32)));
        // FINE-BOOKS C3: the camera's draws and records name copies from the part's first.
        if row_base > 0 {
            let base = row_base as u32;
            draws.iter_mut().for_each(|d| d.first += base);
            self.arg_buf.iter_mut().for_each(|a| a[4] += base);
        }
        stats.plant_candidates = keyed.plant.iter().filter(|&&p| p != Cands::NO_PLANT).count() as u32;
        stats.plants_cut = stats.plants_seen - stats.plants_drawn;
        handing.retain(|w| plant_copies.drawn(w.0 >> 8));
        self.meadow_grid = grid;
        self.order_buf = order;
        self.cands = keyed;
        self.plant_copies = plant_copies;
        let draws_at = stage(&mut cpu, 3);
        let commands = (draws_at - copies_at).saturating_sub(plant_time);
        cpu.draws_us = [patches_at - rows_at, plant_time, copies_at - patches_at, commands]
            .map(|d| d.as_micros() as u32);
        // FINE-BOOKS C4: a guarded list's screen tiles are the whole screen (a guard camera's
        // rectangles are not the list camera's; the mask only bounds work, never the picture).
        if job.marks && !guard.is_exact() && (!needs.is_empty() || !self.picks.is_empty()) {
            needs.clear();
            needs.push(super::layer_b::Need::Full);
        }
        Walked {
            casts, casters, cover_count, draws, steps, layers, bones, live_rows_only, figs, hidden, b_spheres, a_spheres,
            a_sphere_ends, handing, needs, live: live_batch, lap_shifts, new_swap, stats, cpu, stage_at: draws_at, capped, census,
        }
    }

    /// **FINE-BOOKS C3: a walked list finished**: its sun casts laid out in `window` (the map's,
    /// or one over every list's casters: [`sun_window`]) after its camera entries, and its
    /// entries, copies, bones, records and (unless it is the static part) the sun uniform
    /// written through `sink`.
    pub(super) fn lay(&mut self, job: &Job<'_>, walked: Walked, window: Option<super::fine_sun::SunWindow>, sink: &mut impl FineSink) -> FineLists {
        let Walked {
            mut casts, casters, cover_count, draws, steps, layers, bones, live_rows_only, figs, hidden, b_spheres, a_spheres,
            a_sphere_ends, mut handing, needs, live: live_batch, lap_shifts, new_swap, mut stats, mut cpu, stage_at, mut capped, census,
        } = walked;
        let mut stage_at = stage_at;
        let mut stage = |cpu: &mut FineCpu, i: usize| {
            let t = std::time::Instant::now();
            cpu.stage_us[i] += (t - stage_at).as_micros() as u32;
            stage_at = t;
            t
        };
        let p = job.world;
        let (w, h, d) = (p.width, p.height, p.depth);
        let sw = job.switches;
        let raster = job.raster.as_ref();
        // FINE-BOOKS C4: a guarded list keeps the casters whose shadow reaches a receiver tile
        // a guard camera can ask ([`widen_receivers`]).
        let guard = if self.part == Part::Dynamic { Guard::EXACT } else { job.guard };
        let widened = raster.filter(|_| !guard.is_exact()).map(|r| widen_receivers(r, &job.view, guard, p));
        let receivers = widened.as_ref().or(raster);
        let (row_base, row_room) = self.part.rows();
        let entries = &mut self.entry_buf;
        // MODELS-SHADOW: the sun map's window over the casters, each moved into it by whole
        // laps, after the camera's entries.
        let mut casting_plants = Vec::new();
        let sun = window.map(|win| {
            let room = row_room.saturating_sub(entries.len() + cover_count);
            capped |= casts.len() > room;
            casts.truncate(room);
            casts.sort_by_key(|c| c.0);
            let mut sun_draws: Vec<Draw> = Vec::new();
            let mut laps: Vec<(f32, f32)> = Vec::new();
            // A footprint past the window's end (a whole-ring window) is drawn again a lap
            // back, so the read, which wraps into the first lap, finds all of it.
            'casts: for ((m, level), e, c, r) in casts.iter() {
                laps.clear();
                win.laps(*c, *r, w, d, p.wrap_z, &mut laps);
                let lg = self.models[*m].levels[*level as usize];
                let faces = lg.faces;
                for &(sx, sz) in &laps {
                    if receivers.is_some_and(|map| !map.sphere_reaches(*c,*r,sx,sz)) { continue; }
                    if entries.len() + cover_count >= row_room {
                        capped = true;
                        break 'casts;
                    }
                    let mut e = *e;
                    if faces > 0 && job.life_tips && e.sway[2] > 0.5 {
                        casting_plants.push(e.sway[0] as u32);
                    }
                    e.cast[0] = sx;
                    e.cast[1] = sz;
                    let at = entries.len() as u32;
                    entries.push(e);
                    match sun_draws.last_mut() {
                        Some(dr) if dr.first_face == lg.first && dr.first + dr.count == at => dr.count += 1,
                        _ => sun_draws.push(Draw::of(&lg, false, false, at, 1)),
                    }
                }
            }
            // FINE-DIRS: each cast names only the directions that face the sun
            // (`rcFineSunVert`'s test: the sun's x and z over its y).
            let sun_whole: u64 = sun_draws.iter().map(|d| u64::from(d.faces) * u64::from(d.count)).sum();
            let mut sun_draws = if sw.dirs_cull { split_by_dirs(sun_draws, &entries.rows, Toward::Along([win.a, 1.0, win.b])) } else { sun_draws };
            // FINE-BOOKS C3: a cast names its row from the part's first.
            sun_draws.iter_mut().for_each(|d| d.first += row_base as u32);
            // The window's uniform is the picture's: a static list leaves it to the dynamic one.
            if self.part != Part::Static {
                let map = raster.map_or(super::fine_sun::MAP, |r| r.side) as f32;
                let u: [f32; 8] = [win.a, win.b, 1.0 / h as f32, 0.0, win.x0, win.z0, win.kx * 2.0 / map, win.kz * 2.0 / map];
                sink.write(Dev::Sun, 0, bytemuck::cast_slice(&u));
                stats.upload_bytes += std::mem::size_of_val(&u) as u64;
            }
            let faces = sun_draws.iter().map(|d| u64::from(d.faces) * u64::from(d.count)).sum();
            SunList { window: win, draws: sun_draws, steps: None, casters, faces, whole: sun_whole }
        });
        stage(&mut cpu, 4);
        // FIGURE-WHY: a probe may keep the first frame's entries and bones.
        stats.entries = (entries.len() + cover_count) as u32;
        if (stats.entries > 0 || !bones.is_empty()) && super::figure_why::FigureWhy::get().uploads_fine() {
            stats.upload_bytes += self.cover_data.upload(sink);
            stats.upload_bytes += entries.upload(sink, &mut cpu, row_base);
            if !bones.is_empty() {
                debug_assert!(self.part != Part::Static, "a static list poses nothing");
                sink.write(Dev::Bones, 0, bytemuck::cast_slice(&bones));
                stats.upload_bytes += std::mem::size_of_val(bones.as_slice()) as u64;
            }
        } else {
            entries.clear();
        }
        stats.bones = bones.len() as u32 + live_rows_only;
        stats.casters = sun.as_ref().map_or(0, |s| s.casters);
        stats.cast_faces = sun.as_ref().map_or(0, |s| s.faces);
        stats.cast_faces_whole = sun.as_ref().map_or(0, |s| s.whole);
        let _ = sub;
        // Filter only the core's plant inputs; the fixed view and volume shadows keep
        // their normal cells. The original tips retain their stable plant indices.
        let hidden_plants = self.plant_copies.coarse_hidden(stats.plants_drawn);
        // PIC-FINE: the draws as steps over one buffer of indirect records, written with the
        // entries (queue writes, on the device before this frame's submission reads them).
        let mut sun = sun;
        let mut records = 0;
        let mut cull_rows = 0;
        let args = &mut self.arg_buf;
        let steps = steps.map(|steps| {
            // HIDDEN-CULL: the camera's records come first (the sun's name entry rows, not copies).
            cull_rows = args.iter().map(|a| a[4].saturating_add(a[1])).max().unwrap_or(0);
            if let Some(s) = &mut sun {
                let mut list = Vec::new();
                plan_steps(&s.draws, |_| true, args, &mut list);
                s.steps = Some(list);
            }
            records = args.len() as u32;
            let bytes = std::mem::size_of_val(args.as_slice()) as u64;
            // FINE-BOOKS C3: the dynamic list's records go to a buffer of their own, so neither
            // list's records, nor that buffer growing, move the other's.
            let to = if self.part == Part::Dynamic { Dev::DynArgs } else { Dev::Args };
            if args.len() as u64 > self.args_room {
                self.args_room = (args.len() as u64).next_power_of_two();
                sink.remake(to, self.args_room * std::mem::size_of::<Args>() as u64);
            }
            if !args.is_empty() {
                sink.write(to, 0, bytemuck::cast_slice(args));
                stats.upload_bytes += bytes;
            }
            steps
        });
        let chunks = |d: &Draw| d.chunks();
        let calls = |list: &[Step], draws: &[Draw]| list.iter().map(|s| match *s {
            Step::Multi { .. } | Step::Dyn { .. } | Step::Skin { .. } => 1,
            Step::Direct(i) => chunks(&draws[i as usize]),
        }).sum::<u32>();
        stats.calls = match &steps {
            Some(steps) => calls(&steps[0], &draws) + calls(&steps[1], &draws) + calls(&steps[2], &draws)
                + sun.as_ref().map_or(0, |s| calls(s.steps.as_deref().unwrap_or(&[]), &s.draws)),
            None => draws.iter().chain(sun.iter().flat_map(|s| &s.draws)).map(|d| if sw.indexed { chunks(d) } else { d.runs().count() as u32 }).sum(),
        };
        stats.records = records;
        stage(&mut cpu, 5);
        casting_plants.sort_unstable();
        casting_plants.dedup();
        handing.sort_unstable_by_key(|w| w.0);
        handing.dedup_by_key(|w| w.0 >> 8);
        let fit = Fit { view: job.view, size: job.size, lod_size: job.lod_size, switches: sw, epoch: job.epoch, guard, window, capped };
        FineLists {
            draws, steps, layers, has_cover: cover_count != 0, figs, more_figs: None, merged: false, hidden, b_spheres, a_spheres, a_sphere_ends, handing, casting_plants,
            hidden_plants, sun, needs, live: live_batch, lap_shifts, new_swap, stats, cpu, picks: std::mem::take(&mut self.picks), fit, census,
            cull_rows,
        }
    }
}

#[cfg(test)]
#[path = "fine_order_indep.rs"]
mod order_indep;

/// MOVE-TESTS: the kept rows and the partial upload against their laws (no device).
#[cfg(test)]
#[path = "fine_move_indep.rs"]
mod move_indep;

/// DIRS-TESTS: an independent pass over the cull by direction (no device).
#[cfg(test)]
mod dirs_indep;

/// FAR-TESTS: the far cover level's weights and cull against their laws (no device).
#[cfg(test)]
#[path = "fine_far_indep.rs"]
mod far_indep;

#[cfg(test)]
mod tests {
    use super::super::camera::CoreCamera;
    use super::*;

    #[test]
    fn trees_use_instance_room_but_only_figure_layers_take_rows() {
        let mut picks = Vec::new();
        let mut figs = Vec::new();
        let pick = |key| FinePick { key, ..FinePick::default() };
        let cover = figure_row(0., 1., -1, true, 0.);
        let animal = figure_row(0.25, 0.5, 17, false, 0.75);
        assert_eq!(record_pick(&mut picks, &mut figs, 0, pick(7), None), 0);
        assert!(figs.is_empty());
        assert_eq!(record_pick(&mut picks, &mut figs, 0, pick(2), Some(cover)), 0);
        assert_eq!(record_pick(&mut picks, &mut figs, 0, pick(9), None), 2);
        assert_eq!(record_pick(&mut picks, &mut figs, 0, pick(3), Some(animal)), 1);
        assert_eq!(picks, [pick(7), pick(2), pick(9), pick(3)]);
        assert_eq!(figs, [cover, animal]);
        assert_eq!(figs[1][6], 17);
    }

    #[test]
    fn the_cover_walk_starts_after_the_trees_even_when_the_cap_reorders_them() {
        assert_eq!(cover_start(&[0, 1, 2, 3], 3, 4), 3);
        assert_eq!(cover_start(&[0, 1, 2, 3], 4, 4), 4);
        // Two trees, a nearer patch, a figure and a second patch.
        let anchors = [8., 6., 4., 1., 9.].map(|x| [x, 0., 0.]);
        let order = draw_order(5, &anchors, &[true, true, false, false, false], [0.; 3], [None; 2], 3);
        assert_eq!(order, [1, 0, 3, 2, 4]);
        assert_eq!(&order[cover_start(&order, 3, 3)..], &[3, 2, 4]);
    }

    fn instance(key: u64) -> FineInstance {
        FineInstance { key, model: 0, place: FinePlace::Free { pos: [0.; 3], heading: 0. } }
    }

    #[test]
    fn plant_batches_stop_at_the_cap_or_meadow_and_skip_shared_histories() {
        let mut history = Histories::default();
        let n = 16 * cover::CHUNK;
        let mut trees: Vec<_> = (0..n).map(|i| FineInstance {
            key: i as u64, model: 0, place: grown(i as u32, 1.),
        }).collect();
        history.refresh(&trees, |_| unreachable!());
        assert_eq!(plant_batch_len(n, n - 1, &history), n - 1);
        assert_eq!(plant_batch_len(n - 2, n, &history), n - 2);
        assert_eq!(plant_batch_len(1, n, &history), 0);
        // A second occurrence can see a different lap on the very same frame.
        trees[n - 1].key = trees[0].key;
        history.refresh(&trees, |_| {});
        assert_eq!(plant_batch_len(n, n, &history), 0);
        history.refresh(&trees[..n - 1], |_| {});
        assert_eq!(plant_batch_len(n - 1, n, &history), n - 1);
    }

    #[test]
    fn plant_measurements_read_the_held_copy_and_leave_fades_to_draw_order() {
        let size = (800, 600);
        let view = CoreCamera::perspective([18., 0., 0.5], 0., 15., 60., 32.).view(size);
        let camera = PlantCamera {
            planes: &GuardPlanes::exact(&view), size, side: view_side(&view), eye: view.eye,
            period: (32., 32.), wrap_z: false, laps: &[(1, 0)], hold: 2f32.powf(0.25),
            look: LodLook { target_px: 4., hysteresis: 0.25, fade_s: 2. }, level: None, now: 1.,
        };
        let mut models = [brick_model(6, 0.25)];
        let tree = FineInstance { key: 7, model: 0, place: grown(3, 1.) };
        let mut held = InstanceHistory { plant_lap: Some((0, 0)), ..InstanceHistory::default() };
        let mut fresh = InstanceHistory::default();
        let hidden = camera.measure_grown(&tree, &models, &held).unwrap();
        let visible = camera.measure_grown(&tree, &models, &fresh).unwrap();
        assert_eq!((hidden.lap, hidden.at), (None, [0.5, 0., 0.5]));
        assert_eq!((visible.lap, visible.at), (Some(0), [32.5, 0., 0.5]));
        assert_eq!((fresh.plant_lap, fresh.level, held.level), (None, None, None));
        let pick = camera.advance(&tree, &models[0], &mut fresh, visible).pick;
        assert_eq!((pick.key, fresh.plant_lap), (7, Some((1, 0))));
        camera.advance(&tree, &models[0], &mut held, hidden);
        assert!(held.level.is_some());
        assert!(camera.measure_grown(&instance(2), &models, &held).is_none());
        assert!(camera.measure_grown(&tree, &[], &held).is_none());
        models[0].levels.clear();
        assert!(camera.measure_grown(&tree, &models, &held).is_none());
    }

    #[test]
    fn history_follows_a_key_through_reorders_and_duplicates_until_its_last_copy_goes() {
        let mut h = Histories::default();
        h.refresh(&[0, 5, 5, u64::MAX].map(instance), |_| unreachable!());
        let look = LodLook { target_px: 1., hysteresis: 0., fade_s: 2. };
        h.at_mut(1).plant_lap = Some((1, -1));
        h.at_mut(1).step_level(0., 3, 0., &look);
        h.at_mut(2).step_level(2., 3, 1., &look);
        h.at_mut(3).swap = Some(ModelSwap::new(7));
        h.refresh(&[u64::MAX, 0, 5].map(instance), |_| unreachable!());
        assert_eq!(h.at(0).swap, Some(ModelSwap::new(7)));
        assert_eq!(h.at(2).level.unwrap().draw(2., &look), (0, Some((2, 0.5))));
        h.refresh(&[5, u64::MAX, 5].map(instance), |k| assert_eq!(k, 0));
        assert_eq!(h.at(0).plant_lap, Some((1, -1)));
        assert_eq!(h.at(2).plant_lap, Some((1, -1)));
        let mut gone = Vec::new();
        h.refresh(&[8, u64::MAX].map(instance), |k| gone.push(k));
        assert_eq!(gone, [5]);
        h.refresh(&[5, 0, u64::MAX].map(instance), |_| {});
        assert_eq!(h.rows.len(), 3);
        assert_eq!((h.at(0).level, h.at(0).plant_lap, h.at(0).swap), (None, None, None));
        assert_eq!(h.at(2).swap, Some(ModelSwap::new(7)));
        h.refresh(&[], |_| {});
        h.refresh(&[u64::MAX].map(instance), |_| unreachable!());
        assert_eq!(h.at(0).swap, None);
    }

    #[test]
    fn stable_runs_skip_history_probes_even_after_a_splice() {
        let mut h = Histories::default();
        let mut list: Vec<_> = (0..1024).map(instance).collect();
        h.refresh(&list, |_| unreachable!());
        h.probes = 0;
        for (i, inst) in list.iter().enumerate() {
            h.at_mut(i).swap = Some(ModelSwap::new(inst.key as usize));
        }
        assert_eq!(h.probes, 0);
        list.insert(3, instance(2000));
        list.remove(800);
        h.refresh(&list, |k| assert_eq!(k, 799));
        assert!(h.probes <= 4, "{} history map operations", h.probes);
        h.probes = 0;
        list.reverse();
        h.refresh(&list, |_| unreachable!());
        assert!(h.probes <= list.len());
        for (i, inst) in list.iter().enumerate() {
            assert_eq!(h.at(i).swap, (inst.key != 2000).then(|| ModelSwap::new(inst.key as usize)));
        }
    }

    #[test]
    fn a_hidden_tree_keeps_its_lap_and_advances_its_fade_across_both_seams() {
        let size = (800, 600);
        let focus = [-0.5, 4., -0.5];
        let view = CoreCamera::perspective(focus, 30., 25., 35., 25.).view(size);
        let mut model = brick_model(6, 0.25);
        let root = [255., 4., 255.];
        let inst = FineInstance {
            key: 17, model: 5,
            place: FinePlace::Grown { root, quarter: 1, plant: Some(9), exponent: 1., top: 4., morph: PlantMorph::standing(0, [0; 4]) },
        };
        let (pos, axes, _) = plant_frame(root, 1, Some(9), 1., 4.);
        let centre = model_centre(pos, axes, &model);
        let px = px_per_voxel(&view, size, focus);
        let laps = [(0, 0), (-1, -1)];
        let mut camera = PlantCamera {
            planes: &GuardPlanes::exact(&view), size, side: view_side(&view), eye: [view.eye[0], view.eye[1], view.eye[2]],
            period: (256., 256.), wrap_z: true, laps: &laps, hold: 1.,
            look: LodLook { target_px: px * model.finest, hysteresis: 0., fade_s: 2. }, level: None, now: 0.,
        };
        let mut history = InstanceHistory::default();
        let tree = camera.project(&inst, &model, pos, centre, &mut history);
        assert_eq!((tree.lap, tree.at, tree.first, tree.second), (Some(1), focus, 0, None));
        assert_eq!((tree.pick.key, tree.pick.model, tree.pick.px), (17, 5, px));
        assert!(tree.pick.ndc.iter().all(|x| x.abs() < 1e-5));
        camera.now = 1.;
        camera.laps = &[];
        camera.look.target_px *= 2.;
        let hidden = camera.project(&inst, &model, pos, centre, &mut history);
        assert_eq!((hidden.lap, history.plant_lap), (None, Some((-1, -1))));
        camera.now = 2.;
        camera.laps = &laps;
        let back = camera.project(&inst, &model, pos, centre, &mut history);
        assert_eq!((back.first, back.second, back.pick.level), (0, Some((1, 0.5)), 1));
        // A shorter model can replace this one mid-fade.
        model.levels.truncate(1);
        let short = camera.project(&inst, &model, pos, centre, &mut history);
        assert_eq!((short.first, short.second, short.pick.level), (0, Some((0, 0.5)), 0));
        camera.level = Some(7);
        let fixed = camera.project(&inst, &model, pos, centre, &mut history);
        assert_eq!((fixed.first, fixed.second), (0, None));
    }

    #[test]
    fn a_returning_tree_takes_the_nearest_copy_while_its_neighbour_keeps_fading() {
        let model = brick_model(6, 0.25);
        let mut history = Histories::default();
        let mut frame = |keys: &[u32], x, distance, now| {
            let size = (800, 600);
            let view = CoreCamera::perspective([x, 0., 0.5], 0., 15., 60., distance).view(size);
            // At 32 units a quarter voxel covers about four pixels. At 64 it covers two.
            let camera = PlantCamera {
                planes: &GuardPlanes::exact(&view), size, side: view_side(&view), eye: view.eye,
                period: (32., 32.), wrap_z: false, laps: &[(0, 0), (1, 0)], hold: 2f32.powf(0.25),
                look: LodLook { target_px: 4., hysteresis: 0.25, fade_s: 2. }, level: None, now,
            };
            let list: Vec<_> = keys.iter().map(|&k| {
                let mut place = grown(k, 1.);
                if let FinePlace::Grown { ref mut root, .. } = place { root[0] = k as f32; }
                FineInstance { key: u64::from(k), model: 0, place }
            }).collect();
            history.refresh(&list, |_| {});
            list.iter().enumerate().map(|(i, inst)| {
                let pos = [inst.key as f32 + 0.5, 0., 0.5];
                let tree = camera.project(inst, &model, pos, pos, history.at_mut(i));
                (tree.pick.key, tree.lap, tree.at[0], tree.first, tree.second, tree.pick.level)
            }).collect::<Vec<_>>()
        };
        frame(&[1, 0, 0], 14., 32., 0.);
        frame(&[0], 18., 64., 1.);
        // Both wrapped copies are now closer, but the survivor is within the hold band.
        // Only it has a previous level to fade from, halfway through the two seconds.
        assert_eq!(frame(&[1, 0], 18., 64., 2.), [
            (1, Some(1), 33.5, 1, None, 1),
            (0, Some(0), 0.5, 0, Some((1, 0.5)), 1),
        ]);
    }

    #[test]
    fn plant_handover_keeps_every_bayer_boundary_complementary() {
        let slot = (1 << 19) - 1;
        for rank in 0..16 {
            let centre = (rank as f32 + 0.5) / 16.0;
            for alpha in [centre.next_down(), centre, centre.next_up()] {
                let word = handover_word(slot, alpha);
                assert_eq!(word >> 8, slot);
                assert_eq!(word & 255, rank + u32::from(centre < alpha), "alpha {alpha}");
            }
        }
    }

    #[test]
    fn a_tree_handing_over_during_a_level_fade_casts_each_layers_share() {
        assert_eq!(shadow_span(false, false, 0., 0.5), [0., 0.5]);
        assert_eq!(shadow_span(false, true, 0.25, 0.5), [0.25, 0.625]);
        assert_eq!(shadow_span(true, true, 0.25, 0.5), [0., 0.125]);
        let row = figure_row(0.25, 0.5, -1, false, 0.);
        assert_eq!(&row[2..8], &[0.25f32.to_bits(), 0.5f32.to_bits(), u32::MAX, u32::MAX, u32::MAX, 0]);
    }

    #[test]
    fn resetting_levels_drops_a_fade_but_keeps_the_held_plant_copy() {
        let look = LodLook { target_px: 1.0, hysteresis: 0.25, fade_s: 2.0 };
        let mut h = InstanceHistory {
            plant_lap: Some((-1, 0)), swap: Some(ModelSwap::new(3)), ..Default::default()
        };
        h.step_level(0.0, 3, 0.0, &look);
        h.step_level(2.0, 3, 1.0, &look);
        assert_eq!(h.step_level(0.0, 3, 2.0, &look).draw(2.0, &look), (0, Some((2, 0.5))));
        h.forget_model_and_level();
        assert_eq!(h.plant_lap, Some((-1, 0)));
        assert!(h.swap.is_none());
        assert_eq!(h.step_level(1.0, 3, 2.0, &look).draw(2.0, &look), (1, None));
    }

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
        let mut s = Slots::new(entry_slots() + 3, entry_slots() + 200);
        let (f, nf, p, np) = place(&mut s, None, 7, 5).expect("room");
        let (faces, rows) = (f..f + 7, PAL_ALIGN * p..PAL_ALIGN * (p + 5));
        assert!(faces.start >= entry_slots() && rows.start >= entry_slots());
        assert!(faces.end <= rows.start || rows.end <= faces.start, "{faces:?} {rows:?}");
        let again = place(&mut s, Some((f, nf, p, np)), 3, 2).expect("room");
        assert_eq!((again.0, again.2), (f, p));
        assert_eq!(s.free(), u64::from(200 - 3 - 3 - PAL_ALIGN * 2), "only what it holds is taken");
    }

    #[test]
    fn a_refused_model_leaves_the_same_slots_for_retry_after_growth() {
        let mut s = Slots::new(5, 25);
        let old = place(&mut s, None, 5, 2).unwrap();
        assert_eq!(old, (5, 5, 3, 2)); // faces 5..10, palette 12..20
        s.give(3, 2); // both old ranges now have free neighbours on both sides
        assert_eq!(s.free(), 9);
        let before = s.clone();
        // No room for faces, or for rows after moving, shrinking or dropping faces.
        for (faces, rows) in [(10, 2), (8, 4), (3, 5), (0, 6)] {
            assert_eq!(place(&mut s, Some(old), faces, rows), None);
            assert_eq!(s, before, "{faces} faces and {rows} rows");
        }
        assert_eq!(place(&mut s, None, 4, 2), None, "a new model also fails after taking faces");
        assert_eq!(s, before);

        s.grow(45);
        assert_eq!(place(&mut s, Some(old), 8, 4), Some((3, 8, 3, 4)));
        assert_eq!(s.free(), 18);
        assert_eq!(s.take(1), Some(11), "alignment gap");
        assert_eq!(s.take(17), Some(28), "tail");
        assert_eq!(s.free(), 0);
    }

    /// FINE-CAP: an unset, empty, zero or unreadable override keeps the default; a number is
    /// taken (underscores allowed) up to the limit.
    #[test]
    fn the_entries_cap_reads_its_override() {
        for raw in [None, Some(""), Some("0"), Some("-5"), Some("lots")] {
            assert_eq!(entries_cap(raw), DEFAULT_MAX_ENTRIES, "{raw:?}");
        }
        assert_eq!(entries_cap(Some("32768")), 32768);
        assert_eq!(entries_cap(Some(" 65_536 ")), 65536);
        assert_eq!(entries_cap(Some("1")), 1);
        assert_eq!(entries_cap(Some("99999999")), MAX_ENTRIES_LIMIT);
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
        assert_eq!(draw_order(4, &anchors, &[], eye, ring, 4), [0, 1, 2, 3], "all fit: the scene's order");
        assert_eq!(draw_order(4, &anchors, &[], eye, ring, 2), [2, 1, 3, 0], "past the room: nearest first");
        assert_eq!(draw_order(4, &anchors, &[], eye, [None, None], 2), [1, 3, 0, 2], "no wrap: x 98 is far");
        // z wraps on a torus as x does.
        let torus = [Some(100.0), Some(64.0)];
        assert_eq!(draw_order(2, &[[2.0, 0.0, 20.0], [2.0, 0.0, 62.0]], &[], [2.0, 0.0, 1.0], torus, 1), [1, 0]);
        // PLANT-CAP-2: past the room the plants (x 60, 42 away round the seam, and y 30, 30
        // away) come first, nearest first, then the rest nearest first; within the room the
        // scene's order stands.
        let plant = [true, false, false, true];
        assert_eq!(draw_order(4, &anchors, &plant, eye, ring, 2), [3, 0, 2, 1], "plants first, nearest first, then the rest");
        assert_eq!(draw_order(4, &anchors, &plant, eye, ring, 4), [0, 1, 2, 3]);
    }

    /// COVER-FAULTS: past the entries' room the nearest entries are kept, whatever order they
    /// came in; at or under it nothing is cut. FINE-PREP: those kept come out by draw key, equal
    /// keys in the order they came.
    #[test]
    fn past_the_entries_room_the_nearest_are_kept() {
        let mut c = Cands::default();
        // (model, distance) in the order they came: a b c d e.
        for (m, d) in [(4, 9.0), (2, 1.0), (1, 5.0), (2, 3.0), (0, 7.0)] {
            c.push((m, 0, false), EntryGpu { pos: [d; 4], ..EntryGpu::default() }, d);
        }
        let (mut near, mut out) = (Vec::new(), Vec::new());
        let came = |out: &Vec<(u64, u32)>| out.iter().map(|&(_, i)| i).collect::<Vec<_>>();
        c.order(5, &mut near, &mut out);
        assert_eq!(came(&out), [4, 2, 1, 3, 0], "at the room: all kept, by model, model 2's two in the order they came");
        c.order(3, &mut near, &mut out);
        assert_eq!(came(&out), [2, 1, 3], "the three nearest (1, 3, 5), by model");
        c.order(0, &mut near, &mut out);
        assert!(out.is_empty());
    }

    fn grown(slot: u32, handover: f32) -> FinePlace {
        FinePlace::Grown {
            root: [0.0; 3], quarter: 0, plant: Some(slot), exponent: 1.0, top: 1.0,
            morph: PlantMorph { handover, ..PlantMorph::standing(0, [0; 4]) },
        }
    }

    #[test]
    fn duplicate_slots_share_the_last_visible_anchor_even_when_only_b_draws() {
        let mut plants = PlantCopies::default();
        let mut stats = FineStats::default();
        assert!(plants.visit(&grown(4, 0.0)).is_none());
        // A whole instance without a model, then two partial copies across a seam.
        plants.visit(&grown(4, 1.0));
        plants.visit(&grown(4, 0.5)).unwrap().record([1.0, 2.0], true, &mut stats);
        plants.visit(&grown(4, 0.5)).unwrap().record([-99.0, 2.0], false, &mut stats);
        plants.visit(&grown(2, 1.0)).unwrap().record([3.0, 4.0], false, &mut stats);
        assert_eq!(stats.plants_seen, 2);
        assert_eq!(plants.copies(4), Some(1));
        assert_eq!(plants.copies(2), None);
        assert!(plants.mark_drawn(4));
        assert!(!plants.mark_drawn(4));
        assert!(plants.mark_drawn(2));
        let hidden = plants.coarse_hidden(2);
        assert_eq!(hidden.iter().map(|h| (h.slot, h.at)).collect::<Vec<_>>(),
            [(2, Some([3.0, 4.0])), (4, Some([-99.0, 2.0]))]);
    }

    #[test]
    fn a_reused_row_forgets_the_previous_slots_and_their_draws() {
        let mut plants = PlantCopies::default();
        for slot in [5, u32::MAX] {
            plants.visit(&grown(slot, 1.0)).unwrap().record([0.0; 2], true, &mut FineStats::default());
            assert_eq!(plants.copies(slot), Some(1));
        }
        assert!(plants.mark_drawn(5));
        plants.clear();
        for slot in [3, 1] {
            plants.visit(&grown(slot, 1.0)).unwrap().record([1.0; 2], true, &mut FineStats::default());
        }
        assert!(plants.coarse_hidden(0).is_empty());
        for slot in [5, u32::MAX] {
            assert_eq!(plants.copies(slot), None);
            assert!(!plants.drawn(slot));
        }
    }

    /// PLANT-CAP: past the plants' room a plant is kept or left out whole (every copy), the
    /// nearest first by its nearest copy; the rest of the room goes to the other candidates,
    /// nearest first. A plant left out keeps its coarse cells (it is drawn by them, never by
    /// nothing), and only a plant drawn fine hides them.
    #[test]
    fn past_the_plants_room_whole_plants_are_kept_nearest_first_and_the_rest_drawn_coarse() {
        let mut c = Cands::default();
        let plant = |c: &mut Cands, slot: u32, d: f32| {
            let src = Src::Grown { inst: slot, local: 0, lap: 0, level: 0, span: [0.0, 1.0] };
            c.push_plant(Cands::pack_plant(1, 0), src, d, Some(slot));
        };
        // Plant 7: copies at 1 and 50; plant 3: one at 5; plant 9: copies at 9 and 9.5 (in
        // the order they came: 0 1 2 3 4). Cover bricks at 0.5, 2 and 3 (5 6 7).
        plant(&mut c, 7, 1.0);
        plant(&mut c, 9, 9.0);
        plant(&mut c, 3, 5.0);
        plant(&mut c, 7, 50.0);
        plant(&mut c, 9, 9.5);
        for d in [0.5, 2.0, 3.0] {
            c.push((0, 0, false), EntryGpu { pos: [d; 4], ..EntryGpu::default() }, d);
        }
        let (mut near, mut plants, mut out) = (Vec::new(), Vec::new(), Vec::new());
        c.order_plants_first(5, 3, &mut near, &mut plants, &mut out, &mut Vec::new());
        let came: Vec<u32> = out.iter().map(|&(_, i)| i).collect();
        // Plant 7 (2 entries) and plant 3 (1) fill the plants' room of 3; plant 9 does not fit
        // whole, so none of it is kept. The two nearest cover bricks take the room left.
        assert_eq!(came, [0, 2, 3, 5, 6], "plants first (their keys sort first), then the two nearest bricks");
        let drawn: FxHashSet<u32> = out.iter().filter_map(|&(_, i)| c.plant_of(i)).collect();
        assert_eq!(drawn, [7, 3].into_iter().collect(), "plant 9 is left out whole, its near copy too");
        let hidden = |instances: &[FinePlace]| {
            let mut candidates = PlantCopies::default();
            for place in instances {
                if let Some(p) = candidates.visit(place) && matches!(place, FinePlace::Grown { .. }) {
                    p.record([0.5, 0.5], true, &mut FineStats::default());
                    p.drawn = drawn.contains(&p.slot);
                }
            }
            candidates.coarse_hidden(drawn.len() as u32)
        };
        let whole = hidden(&[grown(7, 1.0), grown(3, 1.0), grown(9, 1.0)]);
        for slot in [7, 3, 9] {
            assert_eq!(whole.iter().any(|h| h.slot == slot), drawn.contains(&slot), "plant {slot} is drawn fine or by its coarse cells, never by both or neither");
        }
        // A plant handing over keeps its coarse cells under it, drawn fine or not.
        assert!(hidden(&[grown(7, 0.5)]).is_empty());
        // The trial plant hides all copies, even if another model for the
        // same slot has one visible copy. A rejected entry hides nothing.
        let trial = FinePlace::Plant {
            root: [0.0; 3], quarter: 0, plant: Some(7), exponent: 1.0, top: 1.0,
        };
        let hidden = hidden(&[grown(7, 1.0), grown(9, 1.0), grown(3, 1.0), trial]);
        assert_eq!(hidden.iter().map(|h| (h.slot, h.at)).collect::<Vec<_>>(),
            [(3, Some([0.5, 0.5])), (7, None)]);
        // Plants that fit their room are kept before any nearer brick when the whole room is
        // short: max 3, two plant copies at 100, bricks at 1, 2 and 3.
        let mut c = Cands::default();
        plant(&mut c, 4, 100.0);
        plant(&mut c, 4, 101.0);
        for d in [1.0, 2.0, 3.0] {
            c.push((0, 0, false), EntryGpu { pos: [d; 4], ..EntryGpu::default() }, d);
        }
        c.order_plants_first(3, 3, &mut near, &mut plants, &mut out, &mut Vec::new());
        assert_eq!(out.iter().map(|&(_, i)| i).collect::<Vec<_>>(), [0, 1, 2], "the plant whole, then the nearest brick");
    }

    /// NEAREST-COPY: a plant's fine copy is its nearest round the ring; held past the point
    /// halfway to the next copy until that one is nearer by the hold (the levels' hysteresis
    /// as a distance), then it switches, and is held the other way the same; on z only where
    /// the world wraps on z; with the eye laps away round the ring, the copy beside it.
    #[test]
    fn a_plants_fine_copy_is_its_nearest_and_is_held_past_the_halfway_point() {
        let period = (64.0, 64.0);
        let pos = [10.5, 0.0, 10.5];
        let eye = |x: f32| [x, 0.0, 10.5];
        let hold = 2f32.powf(0.25);
        let copy = |x: f32, held| plant_copy(pos, eye(x), period, false, held, hold);
        assert_eq!(copy(20.0, None), (0, 0));
        // Halfway between the copies at 10.5 and 74.5 is 42.5; past it the held copy stays
        // until it is `hold` times as far as the other: x = (10.5 + 74.5 hold) / (1 + hold).
        let switch = (10.5 + 74.5 * hold) / (1.0 + hold);
        assert!(switch > 44.0, "{switch}");
        assert_eq!(copy(44.0, None), (1, 0), "not held: the nearest");
        assert_eq!(copy(44.0, Some((0, 0))), (0, 0), "held just past halfway");
        assert_eq!(copy(switch - 0.1, Some((0, 0))), (0, 0));
        assert_eq!(copy(switch + 0.1, Some((0, 0))), (1, 0), "nearer by the hold: it switches");
        let back = (74.5 + 10.5 * hold) / (1.0 + hold);
        assert_eq!(copy(back + 0.1, Some((1, 0))), (1, 0), "and is held the other way");
        assert_eq!(copy(back - 0.1, Some((1, 0))), (0, 0));
        assert_eq!(plant_copy(pos, [10.5, 0.0, 60.0], period, true, None, hold), (0, 1), "a torus: z picks the copy too");
        assert_eq!(plant_copy(pos, [10.5, 0.0, 60.0], period, false, None, hold), (0, 0), "a ring: z does not");
        assert_eq!(copy(-120.0, None), (-2, 0), "two laps back round the ring");
        let band: Vec<_> = plant_copy_band(pos, eye(44.0), period, false, hold).collect();
        assert_eq!(band.iter().map(|b| b.0).collect::<Vec<_>>(), [(1, 0), (0, 0)], "the nearest first, then the one within the hold");
        assert_eq!(band[0].1, [74.5, 0.0, 10.5]);
        // At two simultaneous seams, all four corners are exactly equidistant.
        let corner = [42.5, 0.0, 42.5];
        let ties: Vec<_> = plant_copy_band(pos, corner, period, true, 1.0).map(|b| b.0).collect();
        assert_eq!(ties, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert_eq!(plant_copy(pos, corner, period, true, Some((1, 0)), 1.0), (1, 0));
    }

    /// FINE-PREP: a view made again with its numbers moved in their last bits is the same view;
    /// a camera moved by a hundredth of a voxel, or turned, is not.
    #[test]
    fn a_plants_chosen_copy_agrees_with_the_whole_visibility_band() {
        let period = (40., 32.);
        let root = [-19.5, 3., 80.5];
        for wrap_z in [false, true] {
            for hold in [1.0, 1.1, 2.0] {
                for dx in [-80.5, -39.5, 0.49, 0.5, 0.51, 39.5, 40.5, 80.5] {
                    let eye = [dx, 7., 0.5];
                    let band: Vec<_> = plant_copy_band(root, eye, period, wrap_z, hold).map(|b| b.0).collect();
                    for held in band.iter().copied().map(Some).chain([None, Some((7, -3)), Some((0, 1))]) {
                        let expected = held.filter(|l| band.contains(l)).unwrap_or(band[0]);
                        assert_eq!(plant_copy(root, eye, period, wrap_z, held, hold), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn a_view_is_the_same_but_for_its_last_bits() {
        let view = |focus: [f32; 3], yaw: f32| CoreCamera::framing(focus, yaw, 25.0, 35.0, 20.0, (2560, 1440)).view((2560, 1440));
        let a = view([300.0, 40.0, 200.0], 20.0);
        let mut b = a;
        b.eye[0] = f32::from_bits(a.eye[0].to_bits() + 2);
        b.view_proj[3][2] = f32::from_bits(a.view_proj[3][2].to_bits() + 1);
        assert!(same_view(&a, &a) && same_view(&a, &b), "last bits");
        assert!(!same_view(&a, &view([300.01, 40.0, 200.0], 20.0)), "moved a hundredth of a voxel");
        assert!(!same_view(&a, &view([300.0, 40.0, 200.0], 20.01)), "turned");
    }

    /// FINE-PREP: a draw key keeps the order of the (model, level, layer B) it packs.
    #[test]
    fn a_draw_key_orders_as_its_parts() {
        let parts = [(0, 0, false), (0, 0, true), (0, 1, false), (0, 255, true), (1, 0, false), (70_000, 3, true)];
        for w in parts.windows(2) {
            assert!(Cands::pack(w[0]) < Cands::pack(w[1]), "{:?} before {:?}", w[0], w[1]);
        }
        for p in parts {
            assert_eq!(Cands::unpack(Cands::pack(p)), p);
        }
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

    /// The packed dimming above the order's bit uses the candle encoding. Zero reads steady.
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

    /// FINE-GLOW: the glow's fade the plant shade reads (word [2].y) is the timing's, never
    /// below zero.
    #[test]
    fn a_grown_plants_glow_fade_rides_in_its_words() {
        let morph = PlantMorph { id: 1, ..PlantMorph::standing(0, [0; 4]) };
        for (s, want) in [(4.0f32, 4.0f32), (0.0, 0.0), (-1.0, 0.0)] {
            let w = grown_words(&morph, 0, 0, &PlantTiming { glow_fade_s: s, ..PlantTiming::default() })[2][1];
            assert_eq!(f32::from_bits(w), want, "{s}");
        }
    }

    /// GLOW-HAZE: the glow's strength in the bloom the plant shade reads (word [2].z) is the
    /// plant's, never below 1 (a standing plant's is 1).
    #[test]
    fn a_grown_plants_glow_haze_rides_in_its_words() {
        let words = |haze| grown_words(&PlantMorph { haze, id: 1, ..PlantMorph::standing(0, [0; 4]) }, 0, 0, &PlantTiming::default())[2][2];
        for (s, want) in [(5.0f32, 5.0f32), (1.0, 1.0), (0.5, 1.0), (0.0, 1.0), (f32::NAN, 1.0)] {
            assert_eq!(f32::from_bits(words(s)), want, "{s}");
        }
        assert_eq!(PlantMorph::standing(0, [0; 4]).haze, 1.0);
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

    fn entry(x: f32) -> EntryGpu {
        EntryGpu { pos: [x, 0.0, 0.0, 1.0], ..EntryGpu::default() }
    }

    /// FINE-MOVE: the span uploaded runs from the first entry that differs from what the device
    /// holds to the last; a longer list writes its new tail; the same list writes nothing.
    #[test]
    fn only_the_span_that_differs_is_written() {
        let held: Vec<EntryGpu> = (0..8).map(|i| entry(i as f32)).collect();
        assert_eq!(changed_span(&held, &held), (8, 8), "the same: nothing");
        let mut one = held.clone();
        one[3] = entry(30.0);
        assert_eq!(changed_span(&one, &held), (3, 4), "one changed: that one");
        one[6] = entry(60.0);
        assert_eq!(changed_span(&one, &held), (3, 7), "two: the span between");
        let mut longer = held.clone();
        longer.push(entry(8.0));
        assert_eq!(changed_span(&longer, &held), (8, 9), "longer: its new tail");
        assert_eq!(changed_span(&held[..5], &held), (5, 5), "shorter, the rest the same: nothing");
        assert_eq!(changed_span(&held, &[]), (0, 8), "nothing held: all");
        let mut signed = held.clone();
        signed[0].pos[1] = -0.0;
        assert_eq!(changed_span(&signed, &held), (0, 1), "compared by bytes (-0 is not 0)");
    }

    fn brick_model(n: i32, finest: f32) -> Model {
        use crate::fine::{Colour, Fill, Grid, ModelSpec};
        Model::build(&ModelSpec { name: "brick".into(), finest, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..n).map(|i| ([i % 3, 0, i / 3], 0u16, 0))),
            vec![Colour { base: [0.2, 0.7, 0.3], emit: None }]).unwrap()
    }

    #[test]
    fn patch_tiles_follow_each_grid_and_the_shifted_base() {
        use super::super::layer_b::Need;
        let size = (640, 480);
        let view = CoreCamera::orthographic([0.; 3], 0., 0., 48.).view(size);
        let mut model = brick_model(6, 0.25);
        model.levels[1] = model.levels[0].clone();
        model.levels[1].size = 0.5;
        model.levels[1].origin = [-12., 6., 0.];
        let shape = cover::project_patch(&view, &model);
        for dx in [0., 14.] {
            let Need::Rect([x0, y0, x1, y1]) = shape.screen(&view, size, [dx, 0., 0.]) else {
                panic!("a patch in the middle of the view covers a finite rectangle");
            };
            for p in [[dx, 0., 0.], [dx - 12., 6.5, 0.], [dx - 13., 5., 0.]] {
                let [x, y, _] = view.project(p, size).unwrap();
                assert!((x0 as f32..x1 as f32).contains(&x) && (y0 as f32..y1 as f32).contains(&y));
            }
        }
        for level in &mut model.levels { level.faces.clear(); }
        assert_eq!(cover::project_patch(&view, &model).screen(&view, size, [0.; 3]), Need::None);
    }

    #[test]
    fn cover_walk_keeps_lap_order_and_picks_the_nearer_copy() {
        let pos = [8., 3., 2.];
        let size = (640, 360);
        let view = CoreCamera::perspective(pos, 0., 0., 60., 40.).view(size);
        let (focal, depth_scale) = meadow_projection_of(&view, size);
        let models = [brick_model(6, 0.25)];
        let m = &models[0];
        let instances = [FineInstance { key: 7, model: 0, place: FinePlace::Meadow { pos, layered: true, still: false } }];
        let mut history = Histories::default();
        history.refresh(&instances, |_| unreachable!());
        history.at_mut(0).swap = Some(ModelSwap::new(0));
        let mut grid = MeadowGrid::default();
        grid.refresh(&instances, &models, (16., 16.), 8., &mut GridDirty::default());
        // Visit the farther copy first. The middle copy would also be
        // visible, but its tile was omitted from this test's mask.
        let walk = cover::CoverWalk {
            instances: &instances, models: &models, grid: &grid,
            tile_seen: &[0b101], tiles: true, planes: &GuardPlanes::exact(&view), size, lod_size: size,
            shifts: &[(0., 32.), (0., 16.), (0., 0.)], target_px: 2., eye: view.eye,
            focal, depth_scale, side: view_side(&view), needs: true, on: true, cover_far_px: 0.,
        };
        let mut chunk = cover::CoverChunk::default();
        walk.run(&[0], &mut chunk, |i| walk.settled(&history, i));
        let cover::CoverOut::Drawn { spheres: 2, pick, .. } = chunk.out[0] else { panic!("two copies in view") };
        assert_eq!(pick.px, px_per_voxel(&view, size, pos));
        assert_eq!(chunk.cands.first().unwrap().lap, 0);
        assert_eq!(chunk.cands.last().unwrap().lap, 2);
        assert_eq!(chunk.needs.len(), 2);
        for (i, z) in [34., 2.].into_iter().enumerate() {
            assert_eq!(chunk.spheres[i].0[2], z + m.centre[2]);
            assert_eq!(chunk.spheres[i].1, m.radius + 1.5 * m.levels[0].size);
        }
    }

    #[test]
    fn cover_snapshot_leaves_a_changing_patch_to_the_ordered_walk() {
        let pos = [8., 3., 2.];
        let size = (640, 360);
        let view = CoreCamera::perspective(pos, 0., 0., 60., 40.).view(size);
        let models = [brick_model(6, 0.25), brick_model(4, 0.25)];
        let patch = |key| FineInstance {
            key, model: 0, place: FinePlace::Meadow { pos, layered: true, still: false },
        };
        let instances = [instance(1), patch(2), patch(3)];
        let mut grid = MeadowGrid { first: 1, ..MeadowGrid::default() };
        grid.refresh(&instances, &models, (16., 16.), 8., &mut GridDirty::default());
        let walk = cover::CoverWalk {
            instances: &instances, models: &models, grid: &grid, tile_seen: &[0], tiles: true,
            planes: &GuardPlanes::exact(&view), size, lod_size: size, shifts: &[(0., 0.)],
            target_px: 2., eye: view.eye, focal: 1., depth_scale: 1., side: view_side(&view),
            needs: false, on: true, cover_far_px: 0.,
        };
        let mut history = Histories::default();
        history.refresh(&instances, |_| unreachable!());
        let mut fading = ModelSwap::new(1);
        fading.update(0, false, 1., &LodLook { fade_s: 2., ..Default::default() });
        history.at_mut(1).swap = Some(fading);
        history.at_mut(2).swap = Some(ModelSwap::new(0));
        let mut flags = Vec::new();
        let mut chunks = [cover::CoverChunk::default()];
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        pool.install(|| {
            walk.snapshot(&history, &mut flags);
            walk.parallel(&[1, 2], &mut chunks, |i| flags[i - grid.first]);
            assert!(matches!(chunks[0].out[..], [cover::CoverOut::General, cover::CoverOut::Passed]));
            history.at_mut(1).swap = Some(ModelSwap::new(0));
            history.at_mut(2).forget_model_and_level();
            walk.snapshot(&history, &mut flags);
            walk.parallel(&[1, 2], &mut chunks, |i| flags[i - grid.first]);
            assert!(matches!(chunks[0].out[..], [cover::CoverOut::Passed, cover::CoverOut::General]));
        });
    }

    #[test]
    fn only_remade_base_lap_patches_reach_the_resident_table() {
        let models = [brick_model(4, 0.25), brick_model(6, 0.5)];
        let brick = |key, model, x| FineInstance {
            key, model, place: FinePlace::Meadow { pos: [x, 2., 4.], layered: true, still: false },
        };
        let mut list = [brick(10, 0, 1.), brick(11, 1, 9.), brick(12, 0, -1.)];
        let mut grid = MeadowGrid::default();
        let mut dirty = GridDirty::default();
        grid.refresh(&list, &models, (16., 8.), 4., &mut dirty);
        assert_eq!(grid.updated, [0, 1]);
        grid.refresh(&list, &models, (16., 8.), 4., &mut dirty);
        assert!(grid.updated.is_empty(), "camera-only frames have no patch uploads");
        list[2] = brick(12, 0, 12.);
        dirty.models.push(0);
        dirty.instances.extend([2, 2]);
        grid.refresh(&list, &models, (16., 8.), 4., &mut dirty);
        assert_eq!(grid.updated, [0, 2], "each modified patch exactly once");
        grid.refresh(&list, &models, (8., 8.), 4., &mut dirty);
        assert_eq!(grid.updated, [0], "the other patches now need a base shift");
        assert_eq!(&grid.of[1..], &[MeadowGrid::NONE; 2]);
    }

    /// FINE-MOVE: a grid brought up to date row by row (a brick moved, a model put, a brick
    /// turned unlayered) holds what a grid made whole holds, and makes only those rows.
    #[test]
    fn a_grid_kept_row_by_row_is_the_grid_made_whole() {
        let mut models = vec![brick_model(4, 1.0), brick_model(9, 0.5)];
        let wd = (64.0, 32.0);
        let mut list: Vec<FineInstance> = (0..40)
            .map(|i| FineInstance { key: i, model: (i % 2) as usize,
                place: FinePlace::Meadow { pos: [(i * 3 % 64) as f32, 2.0, (i * 5 % 32) as f32], layered: true, still: false } })
            .collect();
        list.push(FineInstance { key: 99, model: 0, place: FinePlace::Free { pos: [3.0, 2.0, 3.0], heading: 0.0 } });
        let whole = |list: &[FineInstance], models: &[Model]| {
            let mut g = MeadowGrid::default();
            g.refresh(list, models, wd, 16.0, &mut GridDirty { all: true, ..GridDirty::default() });
            g
        };
        // Tiles are numbered as first met: compare each instance's tile's box and its row.
        let same = |a: &MeadowGrid, b: &MeadowGrid| {
            assert_eq!(a.rows, b.rows);
            for (n, (&ta, &tb)) in a.of.iter().zip(&b.of).enumerate() {
                assert_eq!(ta == MeadowGrid::NONE, tb == MeadowGrid::NONE, "instance {n}");
                if ta != MeadowGrid::NONE {
                    assert_eq!(a.boxes[ta as usize], b.boxes[tb as usize], "instance {n}'s tile box");
                }
            }
        };
        let mut kept = whole(&list, &models);
        assert_eq!(kept.made, list.len() as u64);
        // One brick moved to another tile.
        list[7].place = FinePlace::Meadow { pos: [60.0, 2.0, 30.0], layered: true, still: false };
        let before = kept.made;
        kept.refresh(&list, &models, wd, 16.0, &mut GridDirty { instances: vec![7], ..GridDirty::default() });
        assert_eq!(kept.made - before, 1);
        same(&kept, &whole(&list, &models));
        // Model 1 put in place: the bricks on it, and only they.
        models[1] = brick_model(12, 0.25);
        let before = kept.made;
        kept.refresh(&list, &models, wd, 16.0, &mut GridDirty { models: vec![1], ..GridDirty::default() });
        assert_eq!(kept.made - before, list.iter().filter(|i| i.model == 1).count() as u64);
        same(&kept, &whole(&list, &models));
        // A brick no longer layered leaves its tile.
        list[4].place = FinePlace::Meadow { pos: [9.0, 2.0, 9.0], layered: false, still: false };
        kept.refresh(&list, &models, wd, 16.0, &mut GridDirty { instances: vec![4], ..GridDirty::default() });
        assert_eq!(kept.of[4], MeadowGrid::NONE);
        same(&kept, &whole(&list, &models));
        // Nothing changed: nothing made.
        let before = kept.made;
        kept.refresh(&list, &models, wd, 16.0, &mut GridDirty::default());
        assert_eq!(kept.made, before);
    }

    // --- FINE-DIRS ---------------------------------------------------------------------------

    /// splitmix64, for fixtures.
    fn next(state: &mut u64) -> f32 {
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    const N: [[f32; 3]; 6] = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]];

    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// Model-frame vector `v` in the world by entry `e`'s axes.
    fn turn(e: &EntryGpu, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| e.ax[i] * v[0] + e.ay[i] * v[1] + e.az[i] * v[2])
    }

    /// `rcore_fine.wgsl`'s facing tests, written out again: whether face `f` of voxel `c` (its
    /// voxel shrunk to share `grow` about its middle, as a grown plant's is; moved by `shift`
    /// along the world's x, as a swaying plant's is) is drawn toward `toward`.
    fn faces_it(e: &EntryGpu, c: [u32; 3], f: usize, grow: f32, shift: f32, toward: Toward) -> bool {
        let size = e.pos[3];
        let vm: [f32; 3] = std::array::from_fn(|a| e.origin[a] + (c[a] as f32 + 0.5) * size);
        let mid_local: [f32; 3] = std::array::from_fn(|a| vm[a] + 0.5 * N[f][a] * size * grow);
        let m = turn(e, mid_local);
        let mid = [e.pos[0] + m[0] + shift, e.pos[1] + m[1], e.pos[2] + m[2]];
        let n = turn(e, N[f]);
        match toward {
            Toward::Eye(eye) => dot(n, [eye[0] - mid[0], eye[1] - mid[1], eye[2] - mid[2]]) > 0.0,
            Toward::Along(d) => dot(n, d) > 0.0,
            Toward::Ball(..) => unreachable!("the shader faces one eye"),
        }
    }

    /// An entry at `pos` with axes `scale` times rotation `q` (a unit quaternion), the second
    /// axis negated when `mirror`; its level's voxel `size`, box from `origin`.
    fn posed_entry(pos: [f32; 3], q: [f32; 4], scale: f32, mirror: bool, size: f32, origin: [f32; 3]) -> EntryGpu {
        let [w, x, y, z] = q;
        let cols = [
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)],
            [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)],
            [2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)],
        ];
        let v = |a: [f32; 3], k: f32| [a[0] * k, a[1] * k, a[2] * k, 0.0];
        EntryGpu {
            pos: [pos[0], pos[1], pos[2], size],
            ax: v(cols[0], scale),
            ay: v(cols[1], if mirror { -scale } else { scale }),
            az: v(cols[2], scale),
            origin: [origin[0], origin[1], origin[2], 0.0],
            k: [-1, 0, 0, 0],
            ..EntryGpu::default()
        }
    }

    fn unit_quat(state: &mut u64) -> [f32; 4] {
        let q: [f32; 4] = std::array::from_fn(|_| next(state) * 2.0 - 1.0);
        let n = dot([q[0], q[1], q[2]], [q[0], q[1], q[2]]) + q[3] * q[3];
        q.map(|v| v / n.sqrt().max(1e-6))
    }

    /// FINE-DIRS: **a face that can face the eye (or the sun) is never left out**: for entries
    /// upright, turned about y, turned any way, scaled and mirrored, at eyes all round, inside
    /// their boxes and on their sides' planes, along directions every way and edge-on, every
    /// face of every voxel of the box that the shader's test would draw is of a direction
    /// [`entry_dirs`] keeps; with a plant's sway (any shift along x) too.
    #[test]
    fn a_face_that_can_face_the_eye_is_never_left_out() {
        let mut st = 7u64;
        let dims = [3u32, 2, 4];
        let mut left_out = 0usize;
        for case in 0..400 {
            let q = match case % 4 {
                0 => [1.0, 0.0, 0.0, 0.0],
                1 => {
                    let a = next(&mut st) * std::f32::consts::TAU;
                    [(0.5 * a).cos(), 0.0, (0.5 * a).sin(), 0.0]
                }
                _ => unit_quat(&mut st),
            };
            let scale = if case % 4 == 0 { 1.0 } else { 0.5 + 2.0 * next(&mut st) };
            let size = [0.125, 0.25, 1.0][case % 3];
            let origin = [-1.5 * size, 0.0, -2.0 * size];
            let pos = [10.0 * next(&mut st), 5.0 * next(&mut st), 10.0 * next(&mut st)];
            let mut e = posed_entry(pos, q, scale, case % 7 == 3, size, origin);
            let sway = case % 5 == 2;
            if sway {
                e.sway = [0.0, 1.0, 1.0, 1.0];
            }
            // Eyes: anywhere near, on the box's side planes (model frame), inside the box.
            let mut towards = Vec::new();
            for k in 0..12 {
                let local: [f32; 3] = std::array::from_fn(|a| {
                    let lo = origin[a];
                    let hi = lo + dims[a] as f32 * size;
                    match (k + a) % 4 {
                        0 => lo,
                        1 => hi,
                        2 => lo + (hi - lo) * next(&mut st),
                        _ => lo + (next(&mut st) * 2.0 - 1.0) * 20.0,
                    }
                });
                let w = turn(&e, local);
                towards.push(Toward::Eye([pos[0] + w[0], pos[1] + w[1], pos[2] + w[2]]));
                let d: [f32; 3] = std::array::from_fn(|_| next(&mut st) * 2.0 - 1.0);
                towards.push(Toward::Along(d));
                // Edge-on to a model axis.
                let a = turn(&e, N[k % 6]);
                let edge = [d[1] * a[2] - d[2] * a[1], d[2] * a[0] - d[0] * a[2], d[0] * a[1] - d[1] * a[0]];
                towards.push(Toward::Along(edge));
            }
            for toward in towards {
                let dirs = entry_dirs(&e, dims, toward);
                left_out += 6 - dirs.count_ones() as usize;
                for z in 0..dims[2] {
                    for y in 0..dims[1] {
                        for x in 0..dims[0] {
                            for f in 0..6 {
                                for (grow, shift) in [(1.0, 0.0), (0.5, 0.0), (1.0, 3.0), (1.0, -3.0)] {
                                    if (shift != 0.0 && !sway) || !faces_it(&e, [x, y, z], f, grow, shift, toward) {
                                        continue;
                                    }
                                    assert!(dirs >> f & 1 == 1, "case {case}: face {f} of voxel {:?} faces {toward:?} but is left out ({dirs:06b}), entry {e:?}", [x, y, z]);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(left_out > 400 * 36 * 2, "the cull leaves directions out at all ({left_out})");
    }

    /// FINE-DIRS, worked by hand: an upright brick seen from above and to one side shows +y and
    /// the two sides turned to the eye; an eye inside its x span keeps both x sides; a parallel
    /// camera looking down at it from the -x, +z side shows +y, -x and +z; the sun overhead shows
    /// only +y.
    #[test]
    fn an_upright_brick_shows_the_three_sides_turned_to_the_eye() {
        let e = posed_entry([10.0, 4.0, 10.0], [1.0, 0.0, 0.0, 0.0], 1.0, false, 0.5, [-2.0, 0.0, -2.0]);
        let dims = [8, 4, 8];
        let bits = |faces: &[u32]| faces.iter().fold(0u8, |m, &f| m | 1 << f);
        // The box spans x and z 8..12, y 4..6.
        assert_eq!(entry_dirs(&e, dims, Toward::Eye([20.0, 30.0, 0.0])), bits(&[1, 3, 4]), "+x, +y, -z");
        assert_eq!(entry_dirs(&e, dims, Toward::Eye([9.0, 30.0, 0.0])), bits(&[0, 1, 3, 4]), "inside x span: both x sides");
        assert_eq!(entry_dirs(&e, dims, Toward::Eye([20.0, 5.0, 0.0])), bits(&[1, 2, 3, 4]), "inside y span: both y sides");
        assert_eq!(entry_dirs(&e, dims, Toward::Eye([10.0, 5.0, 10.0])), fine::ALL_DIRS, "inside the box: all six");
        assert_eq!(entry_dirs(&e, dims, Toward::Along([-1.0, 1.0, 1.0])), bits(&[0, 3, 5]), "parallel: -x, +y, +z");
        assert_eq!(entry_dirs(&e, dims, Toward::Along([0.0, 1.0, 0.0])), bits(&[0, 1, 3, 4, 5]), "the sun overhead: no -y");
    }

    /// FINE-DIRS: an entry posed by bones (or skinned), or whose axes are not one rotation and
    /// scale (a shear, a stretch along one axis), keeps every direction.
    #[test]
    fn a_posed_or_stretched_entry_keeps_every_direction() {
        let toward = Toward::Eye([30.0, 30.0, 30.0]);
        let mut posed = posed_entry([0.0; 3], [1.0, 0.0, 0.0, 0.0], 1.0, false, 1.0, [0.0; 3]);
        assert_ne!(entry_dirs(&posed, [2, 2, 2], toward), fine::ALL_DIRS, "the fixture culls unposed");
        posed.k[0] = 0;
        assert_eq!(entry_dirs(&posed, [2, 2, 2], toward), fine::ALL_DIRS, "posed");
        let mut stretched = posed_entry([0.0; 3], [1.0, 0.0, 0.0, 0.0], 1.0, false, 1.0, [0.0; 3]);
        stretched.ay[1] = 2.0;
        assert_eq!(entry_dirs(&stretched, [2, 2, 2], toward), fine::ALL_DIRS, "stretched");
        let mut sheared = posed_entry([0.0; 3], [1.0, 0.0, 0.0, 0.0], 1.0, false, 1.0, [0.0; 3]);
        sheared.ay[0] = 0.3;
        assert_eq!(entry_dirs(&sheared, [2, 2, 2], toward), fine::ALL_DIRS, "sheared");
    }

    fn level_of(counts: [u32; 6], first: u32, skin: i32) -> LevelGpu {
        let mut spans = [0u32; 7];
        for j in 0..6 {
            spans[j + 1] = spans[j] + counts[j];
        }
        LevelGpu { first, faces: spans[6], skin, spans, dims: [2, 2, 2], quad_first: 0, quads: 0, quad_spans: [0; 7] }
    }

    #[test]
    fn foliage_quads_require_grid_alignment_and_stable_fills_through_the_chain() {
        let mut m = PlantMorph { thins: true, ..PlantMorph::standing(0, [32; 4]) };
        let at = [-2.5, 1.0, 3.5];
        assert!(m.can_draw_quads(at));
        for axis in 0..3 {
            let mut shifted = at;
            shifted[axis] += 0.25;
            assert!(!m.can_draw_quads(shifted));
        }
        m.count = 3;
        m.states[1] = MorphState { look: 2, ..m.states[0] };
        m.states[2] = m.states[0];
        assert!(m.can_draw_quads(at), "only the colour changes");
        m.states[1].fill[3] = 0;
        assert!(!m.can_draw_quads(at), "the middle link can still be shrinking");
        m.stride = 2;
        assert!(m.can_draw_quads(at), "a multi-shape model merges only fixed faces");
    }

    #[test]
    fn camera_runs_keep_layer_boundaries_and_skip_empty_levels_at_the_same_address() {
        let empty = level_of([0; 6], 10, -1);
        let mut leaf = level_of([1; 6], 10, -1);
        leaf.quad_first = 32;
        leaf.quads = 2;
        leaf.quad_spans = [0, 1, 2, 2, 2, 2, 2];
        let models = [ModelGpu::new(vec![empty, leaf], (10, 8, 0, 0))];
        let plant = Cands::pack_plant(0, 1);
        let a = Cands::pack((0, 1, false));
        let b = Cands::pack((0, 1, true));
        let order = [
            (plant, 0), (plant, 1), (plant, 2),
            (Cands::pack((0, 0, false)), 3), (a, 4), (a, 5), (b, 6),
        ];
        let draws: Vec<_> = camera_draws(&order, &models, 2, |_| true)
            .map(|d| (d.plant, d.b, d.first_face, d.faces, d.first, d.count)).collect();
        assert_eq!(draws, [
            (true, false, 32, 2, 0, 2),
            (false, false, 10, 6, 4, 2),
            (false, true, 10, 6, 6, 1),
        ]);
    }

    #[test]
    fn camera_helper_keeps_the_plant_prefix_and_both_layers_global_indices() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let mut leaf = level_of([1; 6], 10, -1);
        leaf.quad_first = 32;
        leaf.quads = 4;
        leaf.quad_spans = [0, 1, 4, 4, 4, 4, 4];
        let models = [ModelGpu::new(vec![level_of([0; 6], 10, -1), leaf, level_of([1; 6], 20, 5),
            level_of([QUAD_CHUNK + 1, 0, 0, 0, 0, 0], 40, -1)], (10, 0, 0, 0))];
        let tree = |l| Cands::pack_plant(0, l);
        let a = |l| Cands::pack((0, l, false));
        let b = |l| Cands::pack((0, l, true));
        let order = [
            (tree(0), 0), (tree(1), 1), (tree(1), 2), (tree(1), 3), (tree(2), 4),
            (a(1), 5), (b(1), 6), (a(2), 7), (b(2), 8), (a(3), 9), (b(3), 10),
        ];
        // An empty level, a pair showing one quad each, a selected but
        // back-facing copy, then a direct draw in front of both layers.
        let dirs = |i: usize, _: [u32; 3]| match i {
            1 | 2 => 1 << fine::DIR_ORDER[0],
            3 => 1 << fine::DIR_ORDER[2],
            _ => fine::ALL_DIRS,
        };
        let mut scratch = vec![[99; 5]];
        for helper in [None, Some(&pool)] {
            let (mut args, mut selected, mut visible) = (Vec::new(), Vec::new(), Vec::new());
            let (plan, _) = CameraPlan::new(true, false).camera(&order, 5, &models, Some(dirs), &mut args,
                &mut scratch, helper, |plan, args| {
                    let trees = camera_draws(&order[..5], &models, PLANT_ENTRIES, |_| true)
                        .inspect(|d| selected.push((d.first, d.count)));
                    plan.record(trees, Some(&dirs), args, |d| visible.push((d.first, d.count, d.faces)));
                }, None);
            assert_eq!(selected, [(1, 3), (4, 1)]);
            assert_eq!(visible, [(1, 2, 1), (4, 1, 6)]);
            assert_eq!(plan.layers, [true; 3]);
            let chunks = 2 * u64::from(QUAD_CHUNK);
            assert_eq!((plan.draws, plan.faces, plan.whole), (8, chunks + 34, chunks + 44));
            assert_eq!(args[0], [6, 2, 0, 4 * leaf.quad_first, 1]);
            assert!(args.iter().map(|r| r[4]).eq([1, 5, 9, 9, 6, 10, 10]));
            assert!(plan.direct.iter().map(|d| d.first).eq([4, 7, 8]));
            let multi = |first, count| Step::Multi { first, count };
            let [a, b, plants] = plan.steps.unwrap();
            assert_eq!(plants, [multi(0, 1), Step::Direct(0)]);
            assert_eq!(a, [multi(1, 1), Step::Direct(1), multi(2, 2)]);
            assert_eq!(b, [multi(4, 1), Step::Direct(2), multi(5, 2)]);
        }
    }

    #[test]
    fn face_runs_count_only_submitted_spans_and_skip_empty_masks() {
        let level = level_of([0, 3, 0, 2, 7, 1], (i32::MAX / 4) as u32 - 1, -1);
        let d = Draw::of(&level, false, false, 0, 128);
        let mut tested = 0;
        let draws = split_with(vec![d], |i, _| {
            assert_eq!(i, tested);
            tested += 1;
            (i / 2) as u8
        });
        assert_eq!(tested, 128);
        let expected = (0..64u8).filter_map(|dirs| {
            let faces: u32 = fine::direction_runs(&level.spans, dirs).map(|r| r.end - r.start).sum();
            (faces > 0).then_some((2 * u32::from(dirs), 2, dirs, faces))
        });
        assert!(draws.iter().map(|r| (r.first, r.count, r.dirs, r.faces)).eq(expected));
        // The last span can exceed the indirect vertex limit even when it has just one face.
        let last = draws.iter().find(|r| r.dirs == 1 << fine::DIR_ORDER[5]).unwrap();
        let mut steps = Vec::new();
        plan_steps(std::slice::from_ref(last), |_| true, &mut Vec::new(), &mut steps);
        assert_eq!(steps, [Step::Direct(0)]);
    }

    #[test]
    fn camera_layers_keep_their_own_order_and_direct_draw_indices() {
        let level = level_of([1; 6], 28, -1);
        let many = level_of([QUAD_CHUNK + 1, 0, 0, 0, 0, 0], 100, -1);
        let rig = level_of([1; 6], 8, 5);
        let far = level_of([1; 6], (i32::MAX / 4) as u32, -1);
        let draws = [
            Draw::of(&level, false, true, 0, 1),
            Draw::of(&level, false, false, 1, 1),
            Draw::of(&many, true, false, 2, 1),
            Draw::of(&level, false, false, 3, 1),
            Draw::of(&rig, true, false, 4, 1),
            Draw::of(&far, false, false, 5, 1),
            Draw::of(&level, true, false, 6, 1),
            Draw::of(&level, false, false, 7, 1),
        ];
        for (indirect, probe) in [(true, false), (false, false), (true, true)] {
            let mut args = Vec::new();
            let mut plan = CameraPlan::new(indirect, probe);
            for d in draws.clone() { plan.push(d, &mut args); }
            let plan = plan.finish(&mut args);
            assert_eq!(plan.layers, [true; 3]);
            let ids: Vec<_> = plan.direct.iter().map(|d| d.first).collect();
            if indirect && !probe {
                assert_eq!(ids, [4, 5]);
            } else {
                assert!(ids.into_iter().eq(0..8));
            }
            if !indirect {
                assert!(plan.steps.is_none() && args.is_empty());
                continue;
            }
            let [a, b, plants] = plan.steps.unwrap();
            let firsts = |steps: &[Step]| {
                let mut out = Vec::new();
                for step in steps {
                    match *step {
                        Step::Direct(i) => out.push(plan.direct[i as usize].first),
                        Step::Multi { first, count } => {
                            out.extend(args[first as usize..(first + count) as usize].iter().map(|r| r[4]));
                        }
                        Step::Dyn { .. } | Step::Skin { .. } => unreachable!("a plan's own steps, without skinned records"),
                    }
                }
                out
            };
            assert_eq!(firsts(&plants), [0]);
            assert_eq!(firsts(&a), [1, 3, 5, 7]);
            assert_eq!(firsts(&b), [2, 2, 4, 6]);
            assert_eq!((a.len(), b.len(), plants.len()), (3, 3, 1));
        }
    }

    /// Compare the ordered (instance, vertex) inputs of the GPU commands with direct draws.
    fn assert_same_vertices(draws: &[Draw], args: &[Args], indices: &[u32]) {
        let mut direct = Vec::new();
        for d in draws {
            for run in d.runs() {
                for chunk in (run.start..run.end).step_by(QUAD_CHUNK as usize) {
                    for entry in d.first..d.first + d.count {
                        for face in chunk..run.end.min(chunk + QUAD_CHUNK) {
                            direct.extend([0, 1, 2, 0, 2, 3].map(|k| (entry, 4 * (d.first_face + face) + k)));
                        }
                    }
                }
            }
        }
        let mut indirect = Vec::new();
        for &[n, count, index, base, first] in args {
            assert!(n > 0 && count > 0);
            for entry in first..first + count {
                for &i in &indices[index as usize..(index + n) as usize] {
                    indirect.push((entry, i.checked_add_signed(base as i32).unwrap()));
                }
            }
        }
        assert_eq!(indirect, direct);
    }

    #[test]
    fn two_short_face_runs_share_a_record_only_for_one_instance() {
        let indices = quad_indices();
        let dirs = (1 << fine::DIR_ORDER[1]) | (1 << fine::DIR_ORDER[3]);
        for (left, gap, right, count, records) in [
            (2, 1, 3, 1, 1),
            (PAIR_RUN, PAIR_GAP, PAIR_RUN, 1, 1),
            (2, 1, 3, 2, 2),
            (PAIR_RUN + 1, 1, 3, 1, 2),
            (2, PAIR_GAP + 1, 3, 1, 2),
            (2, 1, PAIR_RUN + 1, 1, 2),
        ] {
            let level = level_of([5, left, gap, right, 1, 0], 7, -1);
            let draw = Draw { dirs, faces: left + right, ..Draw::of(&level, false, false, 8, count) };
            let mut args = Vec::new();
            assert!(plan_draw(&draw, 0, &mut args, &mut Vec::new()));
            assert_eq!(args.len(), records);
            assert_same_vertices(&[draw], &args, &indices);
        }
    }

    /// FINE-DIRS: a draw is cut where its entries' directions change (in their order), each
    /// part naming its own entries' directions, every entry drawn once; parts of two draws
    /// never join; the records a multi-draw takes are exactly each part's runs of faces, and a
    /// skinned draw stays direct.
    #[test]
    fn a_draw_is_cut_where_its_entries_directions_change_and_records_hold_only_their_runs() {
        let up = posed_entry([0.0, -10.0, 0.0], [1.0, 0.0, 0.0, 0.0], 1.0, false, 1.0, [0.0; 3]);
        let side = posed_entry([20.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], 1.0, false, 1.0, [0.0; 3]);
        let mut posed = up;
        posed.k[0] = 3;
        let entries = vec![up, up, side, up, posed, up, up];
        let level = level_of([3, 1, 4, 1, 5, 9], 100, -1);
        let draws = vec![Draw::of(&level, false, false, 0, 4), Draw::of(&level, false, false, 4, 3)];
        let toward = Toward::Eye([1.0, 0.0, 1.0]);
        let cut = split_by_dirs(draws, &entries, toward);
        let parts: Vec<(u32, u32)> = cut.iter().map(|d| (d.first, d.count)).collect();
        assert_eq!(parts, [(0, 2), (2, 1), (3, 1), (4, 1), (5, 2)], "cut at each change, never across draws");
        for d in &cut {
            for i in d.first..d.first + d.count {
                assert_eq!(d.dirs, entry_dirs(&entries[i as usize], level.dims, toward));
            }
        }
        assert_eq!(cut[3].dirs, fine::ALL_DIRS);
        let mut args = Vec::new();
        let mut steps = Vec::new();
        plan_steps(&cut, |_| true, &mut args, &mut steps);
        assert_same_vertices(&cut, &args, &quad_indices());
        assert_eq!(steps, [Step::Multi { first: 0, count: args.len() as u32 }]);
        let skinned = [Draw { dirs: 0b1000, ..Draw::of(&level_of([1; 6], 0, 0), false, false, 0, 1) }];
        let mut steps = Vec::new();
        plan_steps(&skinned, |_| true, &mut Vec::new(), &mut steps);
        assert_eq!(steps, [Step::Direct(0)]);
    }

    /// FAR-LOOKS: with `cover_far_px = 0`, a 4-level cover brick (0.125..1.0) emits the exact
    /// same candidates and entry bytes as a 3-level brick (0.125..0.5); with `cover_far_px > 0`,
    /// a far brick switches to level 3 (1.0) while a near brick keeps its finer levels.
    #[test]
    fn far_cover_walk_leaves_off_identical_and_picks_one_voxel_level_when_far() {
        use crate::fine::{Colour, Fill, Grid, ModelSpec};
        let m4 = Model::build(
            &ModelSpec { name: "cover".into(), finest: 0.125, anchor: [0.0; 3], levels: 4, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..8).flat_map(|x| (0..8).map(move |z| ([x, 0, z], 0u16, 0)))),
            vec![Colour { base: [0.2, 0.7, 0.3], emit: None }],
        ).unwrap();
        assert_eq!(m4.levels.len(), 4);
        let mut m3 = m4.clone();
        m3.levels.truncate(3);
        let size = (2560, 1440);
        // Level camera inside a 4096x4096 world so near (80 vox) and far (1200 vox) bricks sit in view.
        let cam = super::super::camera::CoreCamera::perspective([2000.0, 10.0, 2000.0], 0.0, 0.0, 35.0, 60.0);
        let view = cam.view(size);
        let (focal, depth_scale) = meadow_projection_of(&view, size);
        let near_pos = [view.eye[0] + view.forward[0] * 80.0, 10.0, view.eye[2] + view.forward[2] * 80.0];
        let far_pos = [view.eye[0] + view.forward[0] * 1200.0, 10.0, view.eye[2] + view.forward[2] * 1200.0];
        let run_walk = |models: &[Model], far_px: f32| -> (Vec<cover::CoverCand>, Vec<EntryGpu>) {
            let instances = vec![
                FineInstance { key: 1, model: 0, place: FinePlace::Meadow { pos: near_pos, layered: true, still: false } },
                FineInstance { key: 2, model: 0, place: FinePlace::Meadow { pos: far_pos, layered: true, still: false } },
            ];
            let mut grid = MeadowGrid::default();
            let mut dirty = GridDirty { all: true, ..GridDirty::default() };
            grid.refresh(&instances, models, (4096.0, 4096.0), 64.0, &mut dirty);
            let mut history = Histories::default();
            history.refresh(&instances, |_| unreachable!());
            for (i, inst) in instances.iter().enumerate() {
                history.at_mut(i).swap = Some(ModelSwap::new(inst.model));
            }
            let tile_seen = vec![u64::MAX; grid.boxes.len()];
            let walk = cover::CoverWalk {
                instances: &instances,
                models,
                grid: &grid,
                tile_seen: &tile_seen,
                tiles: false,
                planes: &GuardPlanes::exact(&view),
                size,
                lod_size: size,
                shifts: &[(0.0, 0.0)],
                target_px: 2.0,
                eye: view.eye,
                focal,
                depth_scale,
                side: view_side(&view),
                needs: false,
                on: true,
                cover_far_px: far_px,
            };
            let mut chunk = cover::CoverChunk::default();
            walk.run(&[0, 1], &mut chunk, |i| walk.settled(&history, i));
            let entries: Vec<EntryGpu> = chunk.cands.iter().enumerate().map(|(i, c)| {
                let inst = if i == 0 { 0 } else { 1 };
                let FinePlace::Meadow { pos, still, .. } = instances[inst].place else { unreachable!() };
                cover_entry(&models[0], c.level, pos, still, focal, inst as i32, 0, false, 0, far_px)
            }).collect();
            (chunk.cands, entries)
        };
        let (c3_off, e3_off) = run_walk(&[m3], 0.0);
        let (c4_off, e4_off) = run_walk(&[m4.clone()], 0.0);
        assert_eq!(c3_off.len(), c4_off.len(), "off: same candidate count");
        for (a, b) in c3_off.iter().zip(&c4_off) {
            assert_eq!((a.key, a.lap, a.level), (b.key, b.lap, b.level), "off: identical draw list");
        }
        assert_eq!(bytemuck::cast_slice::<_, u8>(&e3_off), bytemuck::cast_slice::<_, u8>(&e4_off), "off: byte-identical entries");

        let (c4_on, _) = run_walk(&[m4], 4.5);
        assert!(c4_off.iter().any(|c| c.level == 2) && c4_off.iter().all(|c| c.level != 3), "off uses 0.5, never 1.0");
        assert!(c4_on.iter().any(|c| c.level == 3), "on uses 1.0 level for the far brick");
        assert!(c4_on.iter().all(|c| c.level != 2), "on drops 0.5 level for the far brick");
    }
}

#[cfg(test)]
mod paired_quads {
    use super::{Args, Draw, QUAD_CHUNK, Step, fine, plan_draw, quad_indices};

    // Seen from -x, +y, +z. In model order the first two faces and the three
    // starting at 'second' are visible. The intervening -z and +x faces are hidden.
    fn plant(first_face: u32, second: u32, count: u32) -> Draw {
        let dir = |i: usize| 1u8 << fine::DIR_ORDER[i];
        Draw {
            b: false, plant: true, first_face, faces: 5, skin: -1, first: 7, count,
            spans: [0, 1, 2, 3, second, second + 3, second + 4], dims: [32; 3],
            dirs: dir(0) | dir(1) | dir(4),
        }
    }

    fn check_draw(indices: &[u32], offset: u32, second: u32, count: u32, records: u32) {
        let d = plant(offset, second, count);
        let mut args: Vec<Args> = Vec::new();
        let mut steps = Vec::new();
        assert!(plan_draw(&d, 9, &mut args, &mut steps));
        assert_eq!(steps, [Step::Multi { first: 0, count: records }]);
        assert_eq!(args.len(), records as usize);

        // Interpret the indexed commands as the device would, including negative baseVertex.
        let mut actual = Vec::new();
        for [n, instances, start, base, first] in args {
            let slice = &indices[start as usize..(start + n) as usize];
            for instance in first..first + instances {
                for &index in slice {
                    actual.push((instance, i64::from(index) + i64::from(base as i32)));
                }
            }
        }

        // Originally each run drew all instances before the next run started.
        let mut expected = Vec::new();
        for run in [0..2, second..second + 3] {
            for instance in 7..7 + count {
                for face in run.clone() {
                    let v = 4 * i64::from(offset + face);
                    for corner in [0, 1, 2, 0, 2, 3] {
                        expected.push((instance, v + corner));
                    }
                }
            }
        }
        assert_eq!(actual, expected, "{d:?}");
    }

    #[test]
    fn a_single_plant_draws_both_runs_in_one_record_at_any_arena_offset() {
        let indices = quad_indices();
        for first in [0, 13, 400_000] {
            check_draw(&indices, first, 4, 1, 1);
        }
    }

    #[test]
    fn multiple_instances_and_wide_gaps_keep_separate_runs_in_order() {
        let indices = quad_indices();
        check_draw(&indices, 13, 4, 3, 2);
        check_draw(&indices, 0, QUAD_CHUNK + 3, 1, 2);
    }

    #[test]
    fn a_skinned_pair_stays_direct() {
        let d = Draw { plant: false, skin: 0, ..plant(0, 4, 1) };
        let mut args = Vec::new();
        let mut steps = Vec::new();
        assert!(!plan_draw(&d, 9, &mut args, &mut steps));
        assert_eq!(steps, [Step::Direct(9)]);
        assert!(args.is_empty());
    }
}
