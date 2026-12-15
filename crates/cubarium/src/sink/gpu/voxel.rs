//! `cubarium voxel --sink gpu`: the voxel strip drawn by `cubarium-gpu`'s slab-walk
//! shader instead of by the CPU presenter.
//!
//! # What this file is
//!
//! The half of the voxel GPU path that knows about the **world**. `cubarium_gpu::voxel`
//! owns the texel layout, the shader and the pass; this fills one texel per voxel from a
//! [`VoxelView`] and a [`FloraView`] once per tick, and hands
//! [`cubarium_gpu::VoxelParams`] the palette and every shading constant straight out of
//! [`crate::voxel::present`]. **Nothing here decides what the picture looks like**: the
//! CPU presenter's constants are the definition and this is a second reader of them, so
//! the two renderers cannot disagree about a colour — only about rasterisation, which is
//! what `examples/voxel_fidelity.rs` measures.
//!
//! # Why the plants come through `Stands`
//!
//! `Stands::rebuild` is the CPU presenter's own decomposition of a stand into voxels,
//! with its own placement rules (wood outranks canopy, canopy outranks a sprout, a cell
//! inside rock is dropped) and its own per-stand style. Reimplementing that here to pack
//! it would be a second geometry with the same name. So the packer runs the real one and
//! copies the grid it produces.
//!
//! The one thing it must change is the **style index**: `Stands` numbers styles per
//! stand, up to 65 535 of them, and a texel carries eight bits. Styles are therefore
//! deduplicated by value — every seed bank of one species is one style, and identical
//! stands collapse — and the remapping is memoised per `Stands` index so the dedup is
//! paid once per stand rather than once per voxel. A frame that still needs more than
//! [`MAX_STYLES`] distinct styles paints the excess with style 0 and says how many times.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cubarium_gpu::target::presenter::PresentSample;

use anyhow::{Context, Result, bail};

use cubarium_gpu::wgpu_backend::Gpu;
use cubarium_gpu::voxel::{
    MAX_GLYPHS, MAX_STYLES, PART_ANIMAL_INTERIM, PART_NONE, POSE_ENTRIES, PLANE_GLOW, PLANE_GLYPHS, PLANE_ROOF,
    PLANE_CANOPY, PLANE_SKY, PLANE_STYLES, SLOW_PLANES, FrameClock, Pipelines, VoxelParams, VoxelRenderer, VoxelStaging, VoxelStyle, VoxelTexel, VoxelTextures,
};
use cubarium_voxel::{Material, Materials, VoxelView, World};
use cubarium_voxel_flora::{FaceDraw, Flora, FloraView};

use crate::present::srgb_linear;
use crate::sink::{FrameSink, Output, WebSink};
use crate::voxel::{Lighting, VoxelConfig};
use crate::voxel::animal::{AnimalPart, Animals, Specimen};
use crate::voxel::candle::{self, Candle};
use crate::voxel::colour_fade::{StyleFades, VineFades};
use crate::voxel::glow_ease::{self, Ease, GlowEase, Kind as EaseKind, Target as EaseTarget};
use crate::voxel::sleep;
use crate::voxel::{appearance, colours};
use crate::voxel::figure::{self, AnimalDraw, FigureModels, FigureMotion, FigurePick, FigureTrack, PlantDraw, RigDraw, Spec};
use crate::voxel::model::{ModelLibrary, Tag};
use crate::voxel::present as cpu;
use crate::voxel::project::Projection;
use crate::voxel::stand::{Part, Stands};
use crate::voxel::textures::SpeciesFaces;
use crate::voxel::vine::{self, VineCell};
use cubarium_voxel_fauna::{Fauna, FaunaView};

use super::light::{Canopy, Glow, GlowSet, SkyWorker};
use super::palette::{self, Palette, StyleKey};
use super::pack_timer::{count, lap};
use super::sunvis::{Snapshot, SunVisDriver};
use super::target::{GpuTarget, GpuTargetKind};

// The texel's six entry bits, the renderer's uniform array and the pose's own table agree.
const _: () = assert!(sleep::POSE_ENTRIES == POSE_ENTRIES && POSE_ENTRIES <= 64);

/// The pack oracle: the change-only pack held to the full one (tests and
/// `examples/pack_oracle.rs`).
#[path = "oracle.rs"]
#[doc(hidden)]
pub mod oracle;

/// The fast preview tier's tests on a headless renderer.
#[cfg(test)]
#[path = "fast_preview_tests.rs"]
mod fast_preview_tests;

/// BELLWING-LOOK-TESTS: the bellwing's rig, its pigment rows and the sim's pigment to its drawn
/// colour, against the owner's picks (independent pass).
#[cfg(test)]
#[path = "bellwing_look_indep_tests.rs"]
mod bellwing_look_indep_tests;

/// VEILHOUND-FINE: the Veilhound's states, intents and age reaching its fine rig.
#[cfg(test)]
#[path = "veilhound_fine_tests.rs"]
mod veilhound_fine_tests;

/// VEILHOUND-FINE-TESTS: the Veilhound's fine rig in the app against the package's
/// requirements (independent pass).
#[cfg(test)]
#[path = "veilhound_fine_indep_tests.rs"]
mod veilhound_fine_indep_tests;

/// VH-AGES-TESTS: a Veilhound drawn from the age stage its age since birth has reached
/// (independent pass).
#[cfg(test)]
#[path = "veilhound_age_stages_indep_tests.rs"]
mod veilhound_age_stages_indep_tests;

/// VEILHOUND-CLIPS: the call and the held intent reaching the howl and the display.
#[cfg(test)]
#[path = "veilhound_clips_tests.rs"]
mod veilhound_clips_tests;

/// RS-DRAW: the skewgaze's rig, its landing and its perched mesh.
#[cfg(test)]
#[path = "skewgaze_draw_tests.rs"]
mod skewgaze_draw_tests;

/// RS-DRAW-TESTS: the skewgaze's rig, landing and perched mesh (independent pass).
#[cfg(test)]
#[path = "skewgaze_draw_indep_tests.rs"]
mod skewgaze_draw_indep_tests;

/// GLIDE-TESTS: the skewgaze's glide through the app's fine pass (independent pass).
#[cfg(test)]
#[path = "skewgaze_glide_indep_tests.rs"]
mod skewgaze_glide_indep_tests;

/// TESTS-CLIPS: the call's edge, the leads' validation and the older entries (independent pass).
#[cfg(test)]
#[path = "veilhound_clips_indep_tests.rs"]
mod veilhound_clips_indep_tests;

/// VEILHOUND-DISPLAY: a meeting's display reaching the fine animal and the display clip.
#[cfg(test)]
#[path = "veilhound_display_tests.rs"]
mod veilhound_display_tests;

/// TESTS-DISPLAY: the display around the pose driver's order and the stale cases (independent pass).
#[cfg(test)]
#[path = "veilhound_display_indep_tests.rs"]
mod veilhound_display_indep_tests;

/// PIC-TESTS: the keep's body sizes through a real free-camera view (independent pass).
#[cfg(test)]
#[path = "figure_sight_indep_tests.rs"]
mod figure_sight_indep_tests;

/// BELLWING-WALL-TESTS: a bellwing on a vine wall turned onto the face, from the sim's perch
/// record to the drawn voxels (independent pass).
#[cfg(test)]
#[path = "bellwing_wall_indep_tests.rs"]
mod bellwing_wall_indep_tests;

/// BODY-DRAW-TESTS: colonists drawn as the two base bodies, their switch, poses, skin tone and
/// stand-in pick across a load (independent pass).
#[cfg(test)]
#[path = "colonist_bodies_indep_tests.rs"]
mod colonist_bodies_indep_tests;

/// The renderer hosted in an app: the Godot world view's (H1, D-0005).
#[path = "hosted.rs"]
pub mod hosted;

#[path = "plan_cells.rs"]
mod plan_cells;

/// VINE-ASIDE: the lister thread, where the hosted free camera's vine copies are chosen.
#[path = "lister.rs"]
mod lister;
pub use lister::VineLists;

/// FINE-ASIDE: the fine models' static list made on the lister.
#[path = "fine_aside.rs"]
mod fine_aside;
pub use fine_aside::FineLists;

/// Shader pipelines compiled in the background ahead of need.
#[path = "warm.rs"]
pub mod warm;

#[path = "fine_load.rs"]
mod fine_load;
use fine_load::FineAssets;

/// What the pack reads, copied off the live world (H3).
#[path = "snapshot.rs"]
pub mod snapshot;
mod plants;
pub use plants::PlantSlot;
use snapshot::{Hint, Mirror, PackSnapshot, WaterHint};

/// RENDER-FEED: the field producer, water and pore changes as lane records (RF-ENCODE).
#[path = "feed.rs"]
pub mod feed;

/// RENDER-FEED: the encoder, a version's changes as lists for the GPU-resident world (RF-ENCODE).
#[path = "encode.rs"]
pub mod encode;

/// RENDER-FEED: the presenter's GPU world, composed from the encoder's lists (RF-SWITCH).
#[path = "feed_world.rs"]
mod feed_world;

/// RB-UNTANGLE: the live world's pack prepares off the presenter; the presenter adopts.
#[path = "prepared.rs"]
mod prepared;
use prepared::CoreShape;

/// Capacity for the sim driver, the bio leg's coordinator, the pack and presenter.
/// This bounds both automatic sim pools before they are initialized; explicit worker
/// counts remain a host override. No CPU identifiers or machine topology are assumed.
pub const WORKER_RESERVE: usize = 4;

/// GLOW-EASE round 2: style slots kept free of colour swaps' blends, for the styles a pack
/// makes beside them. A swap's group takes a slot while it runs (two the pack it moves
/// on); one that does not fit waits (round 3: the cell keeps its old colours,
/// `StyleFades::draw`) rather than push texels onto the overflow slot.
const STYLE_FADE_ROOM: usize = 8;

/// POSE-PAR (measurement): a clock move's CPU ms ([`VoxelGpuSink::figure_laps`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FigureLaps {
    pub clocks_ms: f64,
    pub walk_ms: f64,
    pub seen_ms: f64,
    pub set_ms: f64,
    pub pick_ms: f64,
}

/// The knobs `cubarium voxel --sink gpu` takes.
#[derive(Clone, Debug)]
pub struct VoxelGpuSinkOptions {
    /// Where the frames go.
    pub target: GpuTargetKind,
    /// `--gpu-capture`: a PNG of every rendered raster.
    pub capture: Option<PathBuf>,
    /// Read the roof gap from the uploaded table rather than walking the column in the
    /// shader. Both draw the same picture; `--gpu-roof-walk` turns the table off so the
    /// two can be timed against each other.
    pub roof_from_texture: bool,
    /// The baked voxel models organisms are drawn with (package V), or `None` for the
    /// dev-mode glyphs.
    pub models: Option<Arc<ModelLibrary>>,
    /// A face-texture directory under `cfg.textures_dir`, filling whatever it lacks
    /// ([`crate::voxel::textures::load_layers`]): a preview of a few candidate species over
    /// the repository's full set.
    pub textures_under: Option<PathBuf>,
    /// Unsimulated animals drawn from the models' `specimens` (`voxel_specimens` only).
    pub specimens: Vec<Specimen>,
    /// Which of the walk's pipelines the renderer builds ([`Pipelines`]).
    pub pipelines: Pipelines,
}

/// How an offscreen renderer bakes its sky lighting ([`VoxelGpuSink::offscreen_with`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkyBake {
    /// The sky plane at once, on every core but one: a live world.
    Now,
    /// The sky plane in turn behind other previews', on a bounded pool: a still world's.
    Queued,
    /// Never: the picture keeps the open sky it starts with, and no light shafts. The fast
    /// tier alone.
    Never,
}

/// How [`VoxelGpuSink::offscreen_with`] builds a renderer: the fast tier's knobs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffscreenOptions {
    pub pipelines: Pipelines,
    pub sky: SkyBake,
    /// Seconds of the presenter's clock the sky plane takes to ease in when it lands on a
    /// picture already drawn under open sky (`[light] sky_fade_s`); 0 switches at once.
    pub sky_fade_s: f32,
}

impl Default for OffscreenOptions {
    fn default() -> OffscreenOptions {
        OffscreenOptions { pipelines: Pipelines::All, sky: SkyBake::Now, sky_fade_s: 0.0 }
    }
}

impl Default for VoxelGpuSinkOptions {
    fn default() -> VoxelGpuSinkOptions {
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            capture: None,
            roof_from_texture: true,
            models: None,
            textures_under: None,
            specimens: Vec::new(),
            pipelines: Pipelines::All,
        }
    }
}

/// Where a sink's frames go: a [`GpuTarget`] (a window, the panel, a headless image), or
/// [`Offscreen`]: nowhere, for a host that records the renderer's frames itself (the
/// hosted renderer, which reads its raster back on its own ring).
pub trait SinkTarget {
    fn destroy(&mut self, gpu: &Gpu, renderer: &mut VoxelRenderer);
}

impl SinkTarget for GpuTarget {
    fn destroy(&mut self, gpu: &Gpu, renderer: &mut VoxelRenderer) {
        GpuTarget::destroy(self, gpu, renderer);
    }
}

/// No target: the renderer's raster alone. Unlike a [`GpuTarget`] (whose window is tied to
/// its thread) it is `Send`, so a sink with it can move to a presenter thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Offscreen;

impl SinkTarget for Offscreen {
    fn destroy(&mut self, _gpu: &Gpu, _renderer: &mut VoxelRenderer) {}
}

/// Inputs the vine scan can read while the picture thread prepares the other models.
struct VineFrame {
    source: Option<Arc<crate::voxel::vine_fine::live::Source>>,
    view: cubarium_gpu::wgpu_backend::render_core::CoreView,
    size: (u32, u32),
    lod: cubarium_gpu::fine::LodLook,
    now: f64,
    limits: Option<(u32, u32)>,
}

/// The helper's complete selection. Only the device work is outstanding.
struct PlannedVines {
    picked: crate::voxel::vine_fine::draw::Picked,
    uploads: cubarium_gpu::wgpu_backend::mesh_core::VineUploadPlan,
    elapsed: Duration,
}

/// `cubarium voxel --sink gpu`.
pub struct VoxelGpuSink<T: SinkTarget = GpuTarget> {
    /// Shared with the presenting thread, which submits on the same queue.
    gpu: std::sync::Arc<Gpu>,
    renderer: VoxelRenderer,
    target: T,
    /// The render core (`cubarium_gpu::wgpu_backend::render_core`), the free-camera path
    /// beside the walk: built on the first [`Self::render_core`] call, and the content
    /// version its bricks were built from.
    core: Option<(cubarium_gpu::wgpu_backend::render_core::RenderCore, Option<u64>)>,
    /// STEP4-MEASURE: counting asked of the free core ([`Self::free_set_counting`]), kept here
    /// so that a core made after the ask (a new world's first frame makes its core) counts that
    /// first frame too (COUNT-LOAD).
    free_counting: bool,
    /// TRI-WHY: whether the free core's counted frame also takes the fine census
    /// ([`Self::free_set_census`]; off unless a tool asked), kept for a core made later.
    free_census: bool,
    plan_cells: plan_cells::PresenterPlan,
    /// Turns a tick's world into texels.
    packer: Packer,
    capture: Option<PathBuf>,
    /// The lit tier's water animation rate (`[light] water_hz`).
    water_hz: f32,
    /// Whether the water moves every frame rather than in steps (`[light] water_smooth`).
    water_smooth: bool,
    /// The slicer's sky fan: loop steps one frame casts at most (`[light] sky_cut_cell_steps`).
    sky_cut_cell_steps: u64,
    /// Capture-only: draw every staged world as if it were raining ([`Self::set_force_rain`]).
    force_rain: bool,
    /// Capture-only: a scripted weather loop over the world's own
    /// ([`Self::set_weather_preview`]), and the sim time and tick its first frame drew.
    weather_preview: Option<(super::weather::WeatherPreview, Option<(f64, u64)>)>,
    /// Every column's top (highest solid voxel, +1; 0 for an all-air column), `x + z·width`,
    /// for the terrain of this `terrain_version`: where a lightning strike lands, and the
    /// fog's floor.
    tops: (Option<u64>, Vec<u16>),
    /// The sky this world is drawn under, kept while the founding frame dims it.
    founding_sky: Option<([f32; 3], [f32; 3])>,
    /// When the founding frame's pulse started, so a held founding frame keeps its phase.
    founding_since: Option<Instant>,
    /// The lit tier's first world frame waits for its sky plane: the world is founded,
    /// but until the sky plane for its terrain arrives every pack is refused (the world
    /// stays owed) and the founding frame goes on pulsing.
    awaiting_light: bool,
    /// The light shafts' sun-visibility bakes (`[light] volumetric`), or `None`.
    sunvis: Option<SunVisDriver>,
    /// How long the first sky plane eases in over the open sky drawn before it
    /// ([`OffscreenOptions::sky_fade_s`]; 0 at once), and when its ease began.
    sky_fade_s: f32,
    sky_fade: Option<Instant>,
    /// The presenter's clock when a capture runs it ([`Self::set_presenter_clock`]).
    presenter_now: Option<Instant>,
    /// The frame clock in seconds of sim time ([`VoxelGpuSink::set_clock`]).
    clock_s: f64,
    /// GLOW-EASE: the emitter table's cells this frame (scratch).
    emit_cells: Vec<cubarium_gpu::voxel::EmitCell>,
    /// The operator's viewer, fed from this renderer's own readback.
    web: Option<(WebSink, f64)>,
    web_raster: Option<cube_proto::Raster>,
    web_last: Option<Instant>,
    web_frames: u64,
    web_ms: f64,
    // --- measurements ---
    frames: u64,
    ticks_staged: u64,
    /// Ticks whose pack was refused because the GPU still held every staging buffer.
    packs_skipped: u64,
    /// Frames that put an already-drawn raster on a target instead of drawing the world
    /// again. A frame between two ticks is the same picture; this counts how many of
    /// them the renderer was spared.
    reshown: u64,
    /// The presenter's totals as of the last report, so each report is about its own
    /// interval rather than about the whole run.
    presenter_mark: PresentSample,
    /// When the sink opened, for the last report's own rate.
    opened: Instant,
    gpu_ms: f64,
    gpu_stages: [f64; 3],
    present_ms: f64,
    pack_ms: f64,
    capture_ms: f64,
    // --- the model pass (H2) ---
    /// The figures between ticks, when animals are drawn as models (`[figures] animals`).
    figure_track: Option<FigureTrack>,
    vine_presenter: crate::voxel::vine_fine::draw::Presenter,
    /// VINE-VRAM: the core's set of vine allocations the presenter last uploaded into
    /// ([`RenderCore::vine_epoch`]): when it changes, what was uploaded is gone.
    vine_epoch: Option<u64>,
    /// VINE-ASIDE: the vines' copies chosen on the lister ([`lister::VineAside`]; `None`: on
    /// this thread, `vine_presenter`), whether a lister was given up (this sink then stays on
    /// this thread), and the presenter's bake workers.
    vine_aside: Option<lister::VineAside>,
    vine_aside_failed: bool,
    vine_workers: u32,
    /// FINE-ASIDE: the fine models' static list made on the lister ([`fine_aside`]; its link
    /// `None`: on this thread), and ASIDE-STALL's faults, retries and cool-down.
    pub(crate) fine_aside: fine_aside::FineAsideState,
    /// ASIDE-STALL: the fine plants' model source, kept so a plant tracker lost with a lister
    /// job is made afresh without reading the fine models again.
    fine_plant_source: Option<Arc<crate::voxel::fine_plants::Source>>,
    fine_config: crate::voxel::FineConfig,
    /// Prepared during live world open, consumed by the first enabled fine pass.
    fine_assets: Option<Box<FineAssets>>,
    fine_models: Option<Vec<cubarium_gpu::fine::Model>>,
    /// DRONE-THIRD: the drone's model in the fine scene ([`crate::voxel::drone`]), once loaded
    /// with the animals' rigs (`None`: not loaded, or it could not be, said once).
    drone: Option<FineDrone>,
    /// DRONE-THIRD: where the drone is drawn this frame ([`Self::set_drone`]; `None`: not drawn).
    drone_draw: Option<DroneDraw>,
    /// DRONE-THIRD: the face image's rows ([`Self::set_drone_face`]); `None`: the glass clear.
    drone_face: Option<Vec<cubarium_gpu::fine::Colour>>,
    /// DRONE-THIRD: the last `prepare_fine` drew the drone.
    drone_drawn: bool,
    /// FINE-ON: why the fine models could not be read, once tried (drawn without them, never
    /// retried a frame).
    fine_unavailable: Option<String>,
    /// COVER-WIRE: the cover looks' bricks, built off the presenter from the packer's faces
    /// ([`crate::voxel::cover_feed`]); the last build drawn, and its models' place in the fine
    /// scene once uploaded (`None`: owed).
    cover: crate::voxel::cover_feed::CoverBuilder,
    cover_scene: crate::voxel::cover_feed::CoverScene,
    /// FINE-SPIKE: where the last `prepare_fine` spent its time (diagnostics, the meter).
    pub fine_laps: FineLaps,
    /// SHREDDER-APP: each fine animal species and its model in the fine scene (the static
    /// frondgrazer or a rigged species), once loaded.
    fine_species: Vec<(cubarium_voxel_fauna::Founder, usize)>,
    /// FINE-PLANTS: the first of the fine scene's plant slots, once the models loaded.
    fine_plant_model: Option<usize>,
    /// FINE-PLANTS: the plants' models and changes ([`crate::voxel::fine_plants`]), their
    /// species with models on disk, and how a change plays.
    fine_plants: Option<crate::voxel::fine_plants::FinePlants>,
    fine_plant_species: Vec<cubarium_voxel_flora::Species>,
    fine_plant_timing: crate::voxel::fine_plants::Timing,
    /// FINE-PLANTS-2: the plant models' finest voxels along a world voxel's edge.
    fine_plant_per: u16,
    /// FINE-SKIN-APP, SHREDDER-APP: each rigged species' pose driver.
    fine_rigged: Vec<FineRigged>,
    /// FINE-RIG Arm LIVE's source: the frondgrazer's rig, for drawing its model by its mesh.
    fine_live: Option<cubarium_gpu::wgpu_backend::render_core::FineLive>,
    /// LIVE-WARM-2: LIVE's arm being made on a warm-up thread for the fine pass that asked
    /// ([`warm::live_arm`]), until it is handed over.
    fine_live_arm: Option<warm::LiveArmSlot>,
    /// The fine animals' drawn places (world voxels x, z) at the last figure move.
    fine_seen: Vec<(u64, cubarium_voxel_fauna::Founder, [f32; 2])>,
    /// SKEWGAZE-GLIDE: the same bodies' drawn heights (world voxels), for their vertical speed.
    fine_heights: std::collections::HashMap<u64, f32>,
    fine_turn: bool,
    fine_exponent: f32,
    fine_emission: bool,
    fine_voxel_m: f64,
    fine_started: Instant,
    /// WIND-PAUSE: the meadow wind's clock. Running from the sink's start unless told the
    /// world is paused ([`Self::set_world_running`], the hosted presenter's).
    meadow: super::meadow_clock::MeadowClock,
    /// MODELS-SHADOW: whether the fine models cast into the core's sun map (a capture's A/B;
    /// on by default).
    fine_shadows: bool,
    /// MODELS-WORLD: the buildings' settings, their candidates once loaded (on a thread of
    /// their own, [`Buildings`]), the standing buildings the colony last published, the cells
    /// the drawn models stand in for this frame, and a count that moves with any of them.
    buildings: Buildings,
    /// The animal drawn highlighted, and how far toward white.
    figure_highlight: Option<(u64, f32)>,
    /// PIC-COST: the next picture's view and the animal it follows
    /// ([`Self::set_figure_view`]), taken by the next figure move.
    figure_view: Option<(cubarium_gpu::wgpu_backend::render_core::CoreView, Option<u64>)>,
    /// The last frame's figures, for picking.
    figure_pick: Arc<FigurePick>,
    /// The tick the flat tier last moved its figures at (it moves them at the tick rate).
    figure_tick: Option<u64>,
    /// POSE-PAR (measurement): the last clock move's CPU ms on the calling thread: the whole
    /// [`Self::set_clocks`], the figure walk ([`FigureTrack::frame`]), the fine animals' places,
    /// the figures handed to the renderer, and the pick list.
    pub(crate) figure_laps: FigureLaps,
    /// POSE-PAR: the figure walk's helpers (`[figures] pose_threads`), made by the first move
    /// that wants them, on the thread that moves the figures (the hosted presenter): its
    /// own CPUs, not the sim's.
    /// FINE-MOVE: shared with the free camera's core, whose fine pass walks its cover on it.
    pose_pool: Option<std::sync::Arc<rayon::ThreadPool>>,
    /// GPU milliseconds of the model pass over the frames that drew it, and those frames.
    figure_ms: f64,
    figure_frames: u64,
    /// GPU milliseconds of the walk and of the plant pass over the frames that drew the
    /// world, and those frames.
    walk_plant_ms: (f64, f64, u64),
    // --- the pack off the loop (H3) ---
    /// The snapshots' dense water grids ([`snapshot`]).
    mirror: Mirror,
    /// The tick of the world last staged.
    staged_tick: Option<u64>,
    last_pack_ms: f64,
    last_phases: Vec<(&'static str, f64)>,
    /// The run loop's snapshot packed beside its next step ([`Self::pack_beside`]).
    behind: Option<Box<Behind>>,
    /// The ground-cover field drawn as tufts when a live view carries it
    /// ([`crate::voxel::tufts`]); a snapshot carries them among its stands already.
    tufts: crate::voxel::tufts::Tufts,
    /// RB-UNTANGLE: the pack runs on a thread of its own and this sink adopts its packets
    /// ([`Self::split_pack_side`]); `None` while this sink packs for itself.
    split: Option<prepared::Split>,
    /// RENDER-FEED (RF-SWITCH): a hosted live world's GPU world ([`Self::open_feed`]): it
    /// composes the volume and owns the roof and sky planes; `None` for every other sink
    /// (the fixed renderer, the tools), which keep today's texel path.
    feed_world: Option<feed_world::FeedWorld>,
    /// Cumulative model library of the most recent independent pose and its uploaded prefix.
    feed_figures: Option<(Arc<crate::voxel::figure::FigureModels>, usize)>,
}

/// The run loop's pack beside the step ([`VoxelGpuSink::pack_beside`]): the copier, the
/// one snapshot buffer, and whether it holds a tick not yet packed.
struct Behind {
    copier: snapshot::SnapshotCopier,
    snap: PackSnapshot,
    pending: bool,
}

impl VoxelGpuSink<Offscreen> {
    /// A sink with no target, for a host that records and reads back the renderer's frames
    /// itself ([`hosted`]).
    pub fn offscreen(cfg: &VoxelConfig, proj: Projection, models: Option<Arc<ModelLibrary>>) -> Result<Self> {
        Self::offscreen_with(cfg, proj, models, OffscreenOptions::default())
    }

    /// [`VoxelGpuSink::offscreen`] with the fast tier's knobs: which pipelines, how the sky
    /// plane is baked, and how it eases in.
    pub fn offscreen_with(
        cfg: &VoxelConfig,
        proj: Projection,
        models: Option<Arc<ModelLibrary>>,
        o: OffscreenOptions,
    ) -> Result<Self> {
        let options = VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models,
            pipelines: o.pipelines,
            ..Default::default()
        };
        // Hosted torus worlds cannot show the strip; tools can still request it later.
        let mut sink = Self::build(
            cfg, proj, options, Some(warm::shared_gpu()?), cfg.sim.world.wrap().wrap_z,
            |_, _| Ok(Offscreen),
        )?;
        if let Some(l) = sink.packer.light.as_mut() {
            match o.sky {
                SkyBake::Now => {}
                SkyBake::Queued => l.worker = SkyWorker::preview_on(sink.gpu.clone(), cfg.light.sky_bake_cell_steps),
                SkyBake::Never => {
                    l.bake = false;
                    l.current = true;
                }
            }
        }
        if o.sky == SkyBake::Never {
            sink.sunvis = None;
        }
        sink.sky_fade_s = o.sky_fade_s.max(0.0);
        Ok(sink)
    }
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// Open the device and build the renderer for this world and projection, its frames
    /// going to the target `open` makes.
    fn build(
        cfg: &VoxelConfig,
        proj: Projection,
        options: VoxelGpuSinkOptions,
        prepared_gpu: Option<std::sync::Arc<Gpu>>,
        defer_strip: bool,
        open: impl FnOnce(&std::sync::Arc<Gpu>, &mut VoxelRenderer) -> Result<T>,
    ) -> Result<Self> {
        anyhow::ensure!(cfg.figures.supersample > 0, "figures.supersample must be positive");
        if cfg.figures.plants == PlantDraw::Models {
            cfg.plants.validate()?;
            let w = &cfg.sim.world;
            anyhow::ensure!(
                proj.s <= cubarium_gpu::plants::MAX_PX_PER_VOXEL,
                "plants = \"models\" draws at most {} px per voxel, not {}",
                cubarium_gpu::plants::MAX_PX_PER_VOXEL,
                proj.s
            );
            anyhow::ensure!(
                w.width <= 4096 && w.height <= 1024 && w.depth <= 1024,
                "plants = \"models\" packs a cell in 12 + 10 + 10 bits: the world {}x{}x{} is too big",
                w.width,
                w.height,
                w.depth
            );
        }
        let params = params_of(cfg, proj, options.roof_from_texture);
        let opened = Instant::now();
        let gpu = match prepared_gpu {
            Some(gpu) => gpu,
            None => std::sync::Arc::new(crate::sink::gpu::open_device().context("opening the GPU device for --sink gpu")?),
        };
        eprintln!(
            "cubarium voxel: --sink gpu on {} ({:.0} KiB voxel buffers)",
            gpu.name,
            params.upload_bytes() as f64 / 1024.0
        );
        let device_ms = opened.elapsed().as_secs_f64() * 1e3;
        let textures = load_textures(cfg, options.textures_under.as_deref(), &params);
        let textures_ms = opened.elapsed().as_secs_f64() * 1e3 - device_ms;
        let species = SpeciesFaces::of(&textures);
        let mut renderer = if defer_strip {
            VoxelRenderer::with_deferred_strip(&gpu, params, &textures, options.pipelines)?
        } else {
            VoxelRenderer::with_pipelines(&gpu, params, &textures, options.pipelines)?
        };
        renderer.set_walk_skip(cfg.render.walk_skip);
        // The particles' knobs from `[particles]`: every kind off unless its switch is on.
        renderer.set_particle_look(cfg.particles.look());
        // RS-DRAW: the rimling's swarms' dots, from `[particles.rimling]`.
        renderer.set_pod_look(cfg.particles.rimling.look());
        let renderer_ms = opened.elapsed().as_secs_f64() * 1e3 - device_ms - textures_ms;
        super::pack_timer::render_timing(format_args!(
            "sink {}x{} raster {}x{} lit={}: device {device_ms:.0} ms, textures {textures_ms:.0} ms, renderer {renderer_ms:.0} ms",
            params.width, params.depth, params.raster_w, params.raster_h, params.lit
        ));
        let target = open(&gpu, &mut renderer)?;
        let mut packer = Packer {
            specimens: options.specimens.clone(),
            ..Packer::new(
                &params,
                options.models.clone(),
                textures.vine_on,
                species,
                Emission::of(cfg),
            )
        };
        packer.configure(cfg, &params);
        let models_on = cfg.figures.animals == AnimalDraw::Models;
        // SKY-PLANES: whole sky planes bake on this renderer's device.
        if let Some(l) = packer.light.as_mut() {
            l.worker = SkyWorker::spawn_on(gpu.clone(), cfg.light.sky_bake_cell_steps);
        }
        Ok(VoxelGpuSink {
            figure_track: models_on.then(|| {
                FigureTrack::new(cfg.figures.clone(), params.width).wrapping_z(params.wrap_z.then_some(params.depth))
            }),
            vine_presenter: crate::voxel::vine_fine::draw::Presenter::with_workers(cfg.light.vine_fine_workers),
            vine_epoch: None,
            vine_aside: None,
            vine_aside_failed: false,
            vine_workers: cfg.light.vine_fine_workers,
            fine_aside: fine_aside::FineAsideState::default(),
            fine_plant_source: None,
            fine_config: cfg.render.fine.clone(),
            fine_assets: None,
            fine_models: None,
            drone: None,
            drone_draw: None,
            drone_face: None,
            drone_drawn: false,
            fine_unavailable: None,
            cover: Default::default(),
            cover_scene: Default::default(),
            fine_laps: FineLaps::default(),
            fine_species: Vec::new(),
            fine_plant_model: None,
            fine_plants: None,
            fine_plant_species: Vec::new(),
            fine_plant_per: 1,
            fine_plant_timing: {
                let t = encode::life_timing(cfg);
                crate::voxel::fine_plants::Timing {
                    fade_s: t.fade_s,
                    grow_s: t.grow_s,
                    jitter: t.jitter,
                    colour_fade_s: t.colour_fade_s,
                    centre_out: cfg.plants.order == crate::voxel::plant_motion::GrowOrder::CentreOut,
                    hand_s: cubarium_gpu::fine::LodLook::default().fade_s,
                }
            },
            fine_rigged: Vec::new(),
            fine_live: None,
            fine_live_arm: None,
            fine_seen: Vec::new(),
            fine_heights: std::collections::HashMap::new(),
            fine_turn: cfg.plants.turn,
            fine_exponent: cfg.plants.bend_exponent as f32,
            fine_emission: cfg.light.emission,
            fine_voxel_m: cfg.sim.world.voxel_m,
            fine_started: Instant::now(),
            meadow: super::meadow_clock::MeadowClock::start(true, Instant::now()),
            fine_shadows: true,
            buildings: Buildings::new(cfg.render.buildings.clone()),
            figure_highlight: None,
            figure_view: None,
            figure_pick: Arc::new(FigurePick::default()),
            figure_tick: None,
            figure_laps: FigureLaps::default(),
            pose_pool: None,
            figure_ms: 0.0,
            figure_frames: 0,
            walk_plant_ms: (0.0, 0.0, 0),
            gpu,
            renderer,
            target,
            core: None,
            free_counting: false,
            free_census: false,
            plan_cells: Default::default(),
            packer,
            capture: options.capture,
            water_hz: cfg.light.water_hz,
            water_smooth: cfg.light.water_smooth,
            sky_cut_cell_steps: cfg.light.sky_cut_cell_steps,
            force_rain: false,
            weather_preview: None,
            tops: (None, Vec::new()),
            founding_sky: None,
            founding_since: None,
            awaiting_light: false,
            sunvis: params
                .effects
                .volume_on(params.lit)
                .then(|| SunVisDriver::new(f64::from(cfg.light.volumetric_rebake_s))),
            sky_fade_s: 0.0,
            sky_fade: None,
            presenter_now: None,
            clock_s: 0.0,
            emit_cells: Vec::new(),
            web: None,
            web_raster: None,
            web_last: None,
            web_frames: 0,
            web_ms: 0.0,
            frames: 0,
            ticks_staged: 0,
            packs_skipped: 0,
            reshown: 0,
            presenter_mark: PresentSample::default(),
            opened: Instant::now(),
            gpu_ms: 0.0,
            gpu_stages: [0.0; 3],
            present_ms: 0.0,
            pack_ms: 0.0,
            capture_ms: 0.0,
            mirror: Mirror::default(),
            staged_tick: None,
            last_pack_ms: 0.0,
            last_phases: Vec::new(),
            behind: None,
            tufts: Default::default(),
            split: None,
            feed_world: None,
            feed_figures: None,
        })
    }

    /// Feed `web` from this renderer's own readback, at most `rate` times a second.
    pub fn with_web(mut self, web: WebSink, rate: f64) -> Self {
        if rate.is_finite() && rate > 0.0 {
            self.web = Some((web, 1.0 / rate));
        }
        self
    }

    /// Build another projection on the same GPU from the current packed world. No
    /// simulation snapshot, light bake or organism placement is changed by zoom.
    pub(super) fn projected_renderer(&mut self, cfg: &VoxelConfig, proj: Projection) -> Result<VoxelRenderer> {
        let mut p = self.renderer.params();
        p.s = proj.s; p.rise = proj.rise; p.base = proj.base;
        p.raster_w = u32::from(proj.raster_w); p.raster_h = u32::from(proj.raster_h);
        let textures = load_textures(cfg, None, &p);
        let mut next = VoxelRenderer::with_pipelines(&self.gpu, p, &textures, self.renderer.pipelines())?;
        next.inherit_atmosphere(&self.renderer);
        next.set_sky_lift(self.renderer.sky_lift());
        next.set_walk_skip(self.renderer.walk_skip());
        self.packer.glyphs = vec![0; p.glyph_bytes()];
        let used = appearance::atlas_len(p.s, p.rise);
        appearance::write_atlas(p.s, p.rise, &mut self.packer.glyphs[..used]);
        match &self.feed_figures {
            Some((models, _)) => next.put_figure_models(0, &models.voxels()),
            None => next.put_figure_models(0, &self.packer.figure_models.voxels()),
        };
        if self.split.is_some() {
            // RB-UNTANGLE-2: a split sink's packer is the presenter's twin (no planes, stands,
            // animals or palette of its own: a one-cell world's). The new renderer takes the
            // complete prepared state the old one's store holds (the last packet adopted),
            // its own glyphs (they follow the projection) and the texels.
            self.stage_replacement(&mut next);
            next.set_water_visible(self.packer.wet);
            if let Some(sv) = &mut self.sunvis { sv.restore(&mut next); }
            return Ok(next);
        }
        let mut keys = [0; SLOW_PLANES];
        keys[PLANE_ROOF] = self.packer.roof_key;
        keys[PLANE_GLYPHS] = GLYPHS_KEY;
        if let Some(l) = &self.packer.light {
            keys[PLANE_SKY] = l.sky_key;
            keys[PLANE_CANOPY] = l.canopy_key;
            keys[PLANE_GLOW] = if self.packer.incremental { l.glow_set.key } else { l.glow.key };
        }
        let packer = &mut self.packer;
        let tick = self.staged_tick.unwrap_or(0);
        next.stage(keys, |mut out| {
            out.owed.mark_full();
            if let (Some(t), Some(list)) = (packer.plants.as_mut(), out.plants.as_deref_mut()) {
                t.build(&mut packer.palette, true, list);
            }
            let entries = packer.animals.pose_entries();
            if entries.len() > 1 {
                *out.poses = sleep::table(tick, FrameClock::TICK_WRAP, cubarium_voxel_fauna::DT);
                out.poses.entries[1..entries.len()].copy_from_slice(&entries[1..]);
            }
            packer.palette.write(out.styles, out.emit_curves);
            *out.styles_key = packer.palette.version();
            let planes = packer.planes();
            for (i, (dst, src)) in [
                (out.roof, planes.0), (out.glyphs, planes.1), (out.sky, planes.2),
                (out.canopy, planes.3), (out.glow, planes.4),
            ].into_iter().enumerate() {
                if out.write[i] { dst.copy_from_slice(src); }
            }
            cubarium_gpu::voxel::write_upload(&packer.delta.master, p.width, p.height, p.depth,
                out.owed, out.voxels, out.carried);
        });
        next.set_water_visible(packer.wet);
        if let Some(sv) = &mut self.sunvis { sv.restore(&mut next); }
        Ok(next)
    }

    /// RB-UNTANGLE-2: stage `next` (a replacement renderer) from what this sink's renderer's
    /// store holds: every slow plane at its key (the glyphs this sink's own, at
    /// [`GLYPHS_KEY`]), the newest style and pose tables, emit curves and plant list, and the
    /// whole volume from the presenter's texels. Planes are copied only at equal sizes (the
    /// world's, not the projection's); a store never staged leaves `next` blank but for the
    /// texels and glyphs, and the next packet's planes ([`prepared::Refused::PlanesMissing`]).
    fn stage_replacement(&mut self, next: &mut VoxelRenderer) {
        let p = next.params();
        let stored = self.renderer.stored();
        let mut keys = stored.as_ref().map_or([u64::MAX; SLOW_PLANES], |s| s.keys);
        keys[PLANE_GLYPHS] = GLYPHS_KEY;
        let front = &self.packer.delta.master;
        let glyphs = &self.packer.glyphs;
        next.stage(keys, |out| {
            out.owed.mark_full();
            if let Some(s) = &stored {
                if let (Some(dst), Some(src)) = (out.plants, s.plants) {
                    dst.clone_from(src);
                }
                *out.poses = *s.poses;
                let n = out.styles.len().min(s.styles.len());
                out.styles[..n].copy_from_slice(&s.styles[..n]);
                *out.emit_curves = *s.emit_curves;
                *out.styles_key = s.keys[PLANE_STYLES];
            }
            let from: [&[u8]; 5] = match &stored {
                Some(s) => [s.roof, glyphs, s.sky, s.canopy, s.glow],
                None => [&[], glyphs, &[], &[], &[]],
            };
            for (i, (dst, src)) in [out.roof, out.glyphs, out.sky, out.canopy, out.glow].into_iter().zip(from).enumerate() {
                let plane = [PLANE_ROOF, PLANE_GLYPHS, PLANE_SKY, PLANE_CANOPY, PLANE_GLOW][i];
                if out.write[plane] && dst.len() == src.len() {
                    dst.copy_from_slice(src);
                }
            }
            cubarium_gpu::voxel::write_upload(front, p.width, p.height, p.depth, out.owed, out.voxels, out.carried);
        });
    }

    pub(super) fn replace_renderer(&mut self, mut next: VoxelRenderer) {
        // RB-UNTANGLE-3: a split sink's renderers take whole volumes in slices.
        next.set_sliced_whole(self.split.is_some());
        // RENDER-FEED: the GPU world draws into the new renderer's planes, composed again.
        if let Some(f) = self.feed_world.as_mut()
            && let Err(e) = f.rebind(&self.gpu, &mut next)
        {
            eprintln!("cubarium voxel: the GPU world could not take the new renderer: {e:#}");
        }
        // RB-UNTANGLE-4 (pre-split, Astra): the free camera's core reads the new renderer's
        // volume from now on (never the destroyed one's), its bricks rebuilt whole at its next
        // upload.
        if let Some((core, built)) = self.core.as_mut() {
            core.rebind(&self.gpu, &next);
            *built = None;
        }
        let mut old = std::mem::replace(&mut self.renderer, next);
        old.destroy(&self.gpu);
        self.figure_tick = None;
    }

    /// **RENDER-FEED: this hosted live world's volume is composed on the GPU** (RF-SWITCH
    /// checkpoint 2): the GPU world is made over this renderer (its volume, and where the
    /// device can, its roof and sky planes), and when the sky is resident the packer bakes
    /// none (no `SkyWorker`, no read-back, never waiting for light). Call it before the world
    /// is staged and before the pack side splits off. `cfg` is the presentation's config,
    /// `world` the world's own (a hosted config's `sim.world` is not it). Where the GPU world cannot be made
    /// (a device without the limits), today's texel path stays and this says why.
    pub(super) fn open_feed(&mut self, cfg: &VoxelConfig, world: &cubarium_voxel::Config) -> Result<()> {
        let fan = super::light::fan_steps(world);
        let tables = fan.as_ref().map(|f| cubarium_gpu::wgpu_backend::sky_bake::SkyBakeTables {
            steps: &f.steps,
            rays: &f.rays,
            lut: &f.lut,
            wrap_z: world.wrap().wrap_z,
        });
        let e = Emission::of(cfg);
        let glow = cubarium_gpu::wgpu_backend::life_feed::GlowParams { gain: if e.on { e.glow } else { 0.0 }, reach: e.reach };
        let mut feed = feed_world::FeedWorld::new(&self.gpu, &mut self.renderer, world, encode::life_timing(cfg), glow, cfg.plants.bend_exponent as f32, tables)?;
        // FEED-STEP: the clock a changing plant's look follows (`[light] life_step`).
        feed.set_life_step(cfg.light.life_step);
        if feed.sky_resident() {
            self.packer.feed_sky();
        }
        self.feed_world = Some(feed);
        Ok(())
    }

    /// RENDER-FEED: the GPU world takes `e`'s mark style table now (an install, before its
    /// world is staged: the first pack's style plane is then the encoder's).
    /// PRESENT-PACE: this sink's GPU world steps its plant revisions off the presenter
    /// ([`feed_world::FeedWorld::split_revisions`]): the hosted app's live world.
    pub(super) fn split_feed_revisions(&mut self) {
        if let Some(f) = self.feed_world.as_mut() {
            f.split_revisions();
        }
    }

    pub(super) fn feed_styles(&mut self, e: &encode::Encoded) {
        if let Some(f) = self.feed_world.as_mut() {
            f.set_styles(e);
        }
    }

    /// **RF-SWITCH 4c: stage a fed world at its install with no CPU pack** (plan §4.6): the
    /// GPU world composes the whole volume from the install's whole lists, so the renderer's
    /// first pack carries nothing of it (taken as whole: the GPU world's volume counts as up).
    /// What the first frame reads beside it is set here: the glyph plane (this sink's own,
    /// of its projection), the style plane and emit curves (the GPU world's mark table, from
    /// [`Self::feed_styles`]), no poses or plant list (animals publish separately, plants ride the lists), the
    /// weather, the fog floor and the column tops the pack side patches from. The roof, sky,
    /// canopy and glow are the GPU world's ([`Self::feeds_all`]) and never go up from the
    /// store. False when the renderer had no staging buffer (never at an install).
    pub(super) fn stage_fed(&mut self, view: &VoxelView<'_>) -> bool {
        if !self.renderer.can_stage() {
            self.packs_skipped += 1;
            return false;
        }
        let started = Instant::now();
        let p = self.renderer.params();
        let (tops, floor) = super::weather::column_tops(view);
        self.tops = (Some(view.terrain_version), tops);
        self.renderer.set_fog_floor(floor);
        let atmosphere = if p.sky_gradient && view.atmosphere_m3 > 0.0 { (view.atmosphere_m3 as f32 / 1.5).clamp(0.1, 1.0) } else { 0.0 };
        let raining = view.is_raining() && self.weather_preview.is_none();
        let rain_tick = if p.sky_gradient && (raining || self.force_rain) { view.tick as f32 } else { 0.0 };
        self.renderer.update_weather(atmosphere, rain_tick);
        if self.weather_preview.is_none() {
            let mut w = view.weather;
            if self.force_rain && w.mode == cubarium_voxel::weather::RainMode::Clear {
                w.mode = cubarium_voxel::weather::RainMode::Shower;
                w.rain_m_per_s = cubarium_gpu::weather::R0;
            }
            let tops = &self.tops.1;
            self.renderer.set_weather(super::weather::weather_of(&w, |x, z| super::weather::top_of(tops, p.width, x, z)));
        }
        // The GPU world holds the water.
        self.renderer.set_water_visible(true);
        let mut keys = [0; SLOW_PLANES];
        keys[PLANE_GLYPHS] = GLYPHS_KEY;
        let marks = self.feed_world.as_ref().map(|f| f.mark_styles());
        let glyphs = &self.packer.glyphs;
        self.renderer.stage(keys, |out| {
            out.carried.full = true;
            out.carried.bricks.clear();
            if out.write[PLANE_GLYPHS] && out.glyphs.len() == glyphs.len() {
                out.glyphs.copy_from_slice(glyphs);
            }
            if let Some((styles, curves, key)) = marks {
                let n = styles.len().min(out.styles.len());
                out.styles[..n].copy_from_slice(&styles[..n]);
                out.styles[n..].fill(VoxelStyle::default());
                *out.emit_curves = *curves;
                *out.styles_key = key;
            }
        });
        self.ticks_staged += 1;
        self.staged_tick = Some(view.tick);
        let ms = started.elapsed().as_secs_f64() * 1e3;
        self.pack_ms += ms;
        self.last_pack_ms = ms;
        true
    }

    /// A cheap snapshot of the pick pages bound by the submitted draw.
    pub(super) fn feed_picks(&self) -> Option<cubarium_gpu::wgpu_backend::life_feed::PlantPickMap> {
        Some(self.feed_world.as_ref()?.life_draw()?.out.picks)
    }

    /// Whether this sink's volume is the GPU world's ([`Self::open_feed`]).
    pub(super) fn feeds(&self) -> bool {
        self.feed_world.is_some()
    }

    /// Choose the vine representation before the first pack. The hosted encoder takes
    /// the same setting from the packer when it makes the render feed's first lists.
    fn pack_core_vines(&mut self) {
        self.packer.core_vines = true;
        self.packer.vine_tiles = false;
        self.packer.stands.set_vine_cells(true);
    }

    fn core_vines(&self) -> bool {
        self.packer.core_vines
    }

    /// Completed GPU world submissions, each reported once.
    pub(super) fn feed_times(&mut self) -> impl Iterator<Item = feed_world::FeedTimes> + '_ {
        self.feed_world.iter_mut().flat_map(feed_world::FeedWorld::take_times)
    }

    /// RF-SWITCH 4b: whether the GPU world makes every plane the pack made (the volume, the
    /// roof, the sky on the lit tier, the plants' canopy, glow and emitters): only then does
    /// the hosted pack stop packing. A device without `R8Uint` storage keeps the roof and the
    /// sky on today's path, and with them the packer.
    pub(super) fn feeds_all(&self) -> bool {
        let f = self.renderer.feed_planes();
        self.feeds() && f.volume && f.roof && (f.sky || !self.renderer.params().lit) && f.life
    }

    /// RENDER-FEED: no frame is shown yet: the GPU world is loading, or holds a carried
    /// version it has not applied.
    pub(super) fn feed_withholds(&self) -> bool {
        self.feed_world.as_ref().is_some_and(|f| f.withholds())
    }

    /// COVER-PAUSED: the cover looks want frames while a build runs (the next frame takes it
    /// in), and until its bricks and paint are in the fine pass; a still camera over a paused
    /// world otherwise never draws an edit's or an install's ground cover. All three end on
    /// their own (a build finishes, the puts and the paint are made by the frames).
    pub fn cover_owed(&self) -> bool {
        self.cover.busy() || self.cover_scene.owed() > 0 || self.cover_scene.paint_owed
    }

    /// RENDER-FEED: the GPU world wants frames whether or not anything moved (the load, the
    /// compose's leftover, the sky bake).
    pub fn feed_owed(&self) -> bool {
        self.feed_world.as_ref().is_some_and(|f| f.owed())
    }

    /// **RENDER-FEED: one frame of the GPU world** (`feed_world`'s header), recorded and
    /// submitted before the frame's own draw: `carried` when this frame's upload carried the
    /// renderer's waiting pack (the flip). A whole sky bake landing eases in as a fresh sky
    /// plane did.
    pub(super) fn feed_frame(&mut self, carried: bool) -> Result<()> {
        self.feed_frame_after(carried, &mut None, None, &mut Default::default()).map(drop)
    }

    /// [`Self::feed_frame`] for the free camera's `picture`, submitted with its `uploads`;
    /// FINISH-ASIDE: its encoders finished as `finish` says.
    fn feed_frame_after(
        &mut self, carried: bool, uploads: &mut Option<cubarium_gpu::wgpu_backend::finish_aside::Finishing>,
        picture: Option<(&cubarium_gpu::wgpu_backend::render_core::CoreView, (u32, u32))>,
        finish: &mut cubarium_gpu::wgpu_backend::finish_aside::PictureFinish,
    ) -> Result<Option<PlantScan>> {
        let Some(feed) = self.feed_world.as_mut() else { return Ok(None) };
        let core = self.core.as_mut().map(|(c, _)| c);
        if carried || (feed.fine_next.is_none() && feed.fine_plants.is_none() && feed.withholds()) {
            feed.fine_next.clone_from(&self.packer.fed_plants);
        }
        // Keep the GPU calls and the feed's own budget clock on this thread.
        // Helpers can filter and match rows, never advance a handover.
        let mut scan = None;
        let f = if let Some((view, size)) = picture
            && self.fine_config.enabled && self.fine_models.is_some()
            && let Some(fp) = self.fine_plants.as_mut()
            && let Some(pool) = self.pose_pool.as_deref().filter(|p| p.current_num_threads() > 1)
            && core.as_ref().is_some_and(|c| c.culls_life(view))
        {
            let p = self.renderer.params();
            let world = (p.width as f32, p.depth as f32, p.wrap_z);
            let target = self.fine_config.target_px(size.1);
            let per = self.fine_plant_per;
            let species = &self.fine_plant_species;
            let result = &mut scan;
            pool.in_place_scope(|scope| {
                feed.frame(&self.gpu, &mut self.renderer, core, carried, self.clock_s, uploads, finish, |rows| {
                    if rows.len() < PARALLEL_PLANTS { return; }
                    let rows = Arc::clone(rows);
                    scope.spawn(move |_| {
                        let list = fp.filter_feed(&rows, species);
                        let rank = |list| {
                            let proximity = plant_near::plant_proximity(view, size, target, per, world);
                            PlantScan::new(list, &proximity, &plant_distance(view, world), pool)
                        };
                        *result = Some(if fp.needs_match(&list) {
                            // Already on the pose pool. Let its other helpers
                            // rank while this one walks the two publications.
                            let publication = list.clone();
                            let (matched, mut scan) = rayon::join(move || fp.match_rows(&publication), || rank(list));
                            scan.matched = Some(Box::new(matched));
                            scan
                        } else {
                            rank(list)
                        });
                    });
                })
            })?
        } else {
            feed.frame(&self.gpu, &mut self.renderer, core, carried, self.clock_s, uploads, finish, |_| {})?
        };
        if f.sky_swapped && self.sky_fade_s > 0.0 && self.frames > 0 {
            self.renderer.set_sky_lift(1.0);
            self.sky_fade = Some(self.presenter_now.unwrap_or_else(Instant::now));
        }
        Ok(scan)
    }

    /// Resident compiled-pipeline reuse counters for this sink's device.
    pub fn pipeline_cache_stats(&self) -> cubarium_gpu::pipeline_cache::Stats {
        self.gpu.pipeline_cache_stats()
    }

    /// Replace the colony plan and its highlighted cells beside the volume, including
    /// before the first frame creates its render core.
    pub fn set_colony_plan_marks(&mut self, marks: &cubarium_voxel_sim::colony::ColonyMarks, highlight: &[[u32; 3]]) {
        self.update_plan_marks(Arc::new(marks.clone()), Arc::from(highlight));
    }

    fn update_plan_marks(&mut self, marks: Arc<cubarium_voxel_sim::colony::ColonyMarks>, highlight: Arc<[[u32; 3]]>) -> bool {
        let changed = self.plan_cells.update(marks, highlight);
        if changed && let Some((core, _)) = self.core.as_mut() {
            self.plan_cells.apply(core);
        }
        changed
    }

    /// The render path switch's free-camera side: the newest finished frame's world drawn
    /// by the render core through `view` at `size` (the sRGB picture and each pass's GPU
    /// time), the walk's own frame untouched. The bricks are rebuilt in full when the world
    /// changed since the last call (0.05 ms on the wide world), or over `dirty` boxes alone
    /// when the caller knows them (the snapshot's dirty tiles).
    pub fn render_core(
        &mut self,
        view: &cubarium_gpu::wgpu_backend::render_core::CoreView,
        look: cubarium_gpu::wgpu_backend::render_core::CoreLook,
        size: (u32, u32),
        dirty: Option<&[cubarium_gpu::wgpu_backend::render_core::TileBox]>,
    ) -> Result<(Vec<u8>, Option<cubarium_gpu::wgpu_backend::render_core::CoreTimes>)> {
        use cubarium_gpu::wgpu_backend::render_core::RenderCore;
        let look = sun_allowed(look);
        let version = Some(self.renderer.content_version());
        match &mut self.core {
            None => {
                // Pipelines compiled ahead (`super::warm`, RCG-WARM) when there are some for
                // this world; otherwise compiled here, on the calling thread.
                let mut core = match warm::core_for(&self.renderer) {
                    warm::CoreWarm::Ready(pipes) => RenderCore::with_pipelines(&self.gpu, &self.renderer, &pipes)?,
                    _ => RenderCore::new(&self.gpu, &self.renderer)?,
                };
                core.sky_cut().set_cell_steps(self.sky_cut_cell_steps);
                if let Some(f) = self.feed_world.as_ref() {
                    core.set_life_draw(f.life_draw());
                }
                self.plan_cells.apply(&mut core);
                core.set_census_counts(self.free_census);
                if self.free_counting {
                    core.set_counting(&self.gpu, true);
                }
                self.core = Some((core, version));
            }
            Some((core, built)) if *built != version => {
                match dirty {
                    Some(tiles) => core.update_tiles(&self.gpu, tiles)?,
                    None => core.rebuild_bricks(&self.gpu)?,
                };
                *built = version;
            }
            Some(_) => {}
        }
        self.prepare_fine(size, view)?;
        let (core, _) = self.core.as_mut().unwrap();
        let now = self.presenter_now.unwrap_or_else(Instant::now);
        core.set_presentation_seconds(Some(now.saturating_duration_since(self.opened).as_secs_f64()));
        mesh_frame_inputs(core, &self.gpu, &self.renderer, &self.packer.delta.master, look)?;
        // MODELS-WORLD: the cells the drawn building models stand in for leave the meshes.
        core.set_hidden_cells(&self.gpu, &self.buildings.hidden)?;
        if let Some(feed) = &self.feed_world { core.sync_shadow_feed(feed.shadow_feed(), look); }
        core.render(&self.gpu, &self.renderer, view, look, size)
    }

    /// MODELS-WORLD: the buildings' settings in force.
    pub fn buildings_config(&self) -> &crate::voxel::buildings::BuildingsConfig {
        &self.buildings.config
    }

    /// MODELS-WORLD: the buildings' settings from the next frame on (a candidate switched
    /// cross-fades; drawing them off leaves today's picture).
    pub fn set_buildings_config(&mut self, config: crate::voxel::buildings::BuildingsConfig) {
        if config != self.buildings.config {
            if config.models_dir != self.buildings.config.models_dir {
                self.buildings.reset();
            }
            self.buildings.config = config;
            self.buildings.revision += 1;
        }
    }

    /// MODELS-WORLD: the standing buildings and beacons to draw (the colony's newest marks).
    pub fn set_standing(&mut self, list: Vec<crate::voxel::buildings::Standing>) {
        if list != self.buildings.standing {
            self.buildings.standing = list;
            self.buildings.revision += 1;
        }
    }

    /// MODELS-SHADOW: take the building candidates if their loader has finished since (a
    /// cheap look, no wait): the revision moves when they come in, so a still camera over a
    /// paused world draws them once. Nothing while none are loading.
    pub fn poll_buildings(&mut self) {
        if self.buildings.config.enabled {
            self.buildings.poll();
        }
    }

    /// MODELS-WORLD: moves whenever what the buildings draw may change.
    pub fn buildings_revision(&self) -> u64 {
        self.buildings.revision
    }

    /// MODELS-WORLD: the loaded candidates (`None` until they are), and why they could not
    /// be, once tried.
    pub fn buildings_library(&self) -> (Option<&crate::voxel::buildings::Library>, Option<&str>) {
        (self.buildings.lib.as_deref(), self.buildings.unavailable.as_deref())
    }

    /// MODELS-WORLD: wait (at most `limit`) for the candidates to load (captures and tests;
    /// the app never waits: the buildings appear when they are in).
    pub fn wait_buildings(&mut self, limit: Duration) -> bool {
        let t = Instant::now();
        self.buildings.start(self.fine_voxel_m);
        while t.elapsed() < limit {
            self.buildings.poll();
            if self.buildings.lib.is_some() || self.buildings.unavailable.is_some() {
                return self.buildings.lib.is_some();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// The same fine trial setting for the desktop and the hosted Godot session.
    pub fn set_fine_enabled(&mut self, enabled: bool) {
        self.fine_config.enabled = enabled;
    }

    /// BELLWING-LOOK, for captures: every tinted rig's body drawn as if it carried these
    /// pigment amounts (`render.fine.pigment_override`); `None`: each its own.
    pub fn set_fine_pigment_override(&mut self, amounts: Option<[f32; 2]>) {
        self.fine_config.pigment_override = amounts;
    }

    /// BELLWING-PERCH: what a landed bellwing looks like from the next frame on
    /// (`render.fine.bellwing_perch` and its two times); every bellwing's pose starts afresh,
    /// the models stay. `Err`: the loaded rig lacks the clips (the setting is kept, the
    /// bellwings hold the hovering pose).
    pub fn set_fine_bellwing_perch(&mut self, perch: crate::voxel::BellwingPerch, fold_s: f64, idle_s: f64) -> Result<()> {
        self.fine_config.bellwing_perch = perch;
        self.fine_config.bellwing_perch_fold_s = fold_s;
        self.fine_config.bellwing_perch_idle_s = idle_s;
        let clips = crate::voxel::fine::bellwing_perch(&self.fine_config);
        for r in self.fine_rigged.iter_mut().filter(|r| r.founder == cubarium_voxel_fauna::Founder::Bellwing) {
            r.driver.set_perch(clips.as_ref()).map_err(|e| anyhow::anyhow!("render.fine.bellwing_perch {:?}: {e}", perch.name()))?;
        }
        Ok(())
    }

    /// SHREDDER-APP, a capture's A/B: the fine rigs in force from the next frame on (the
    /// fine models reload and the pass starts afresh; the old form's fields are dropped).
    pub fn set_fine_rigs(&mut self, rigs: std::collections::BTreeMap<String, crate::voxel::FineRig>) -> Result<()> {
        self.fine_config.rigs = rigs;
        self.fine_config.rig_dir = None;
        self.fine_config.rig_per_world = None;
        self.fine_assets = None;
        self.fine_models = None;
        self.fine_unavailable = None;
        self.fine_species.clear();
        self.fine_rigged.clear();
        self.fine_plant_model = None;
        self.fine_plants = None;
        self.fine_live = None;
        self.drone = None;
        if let Some((core, _)) = &mut self.core {
            if core.fine_stats().is_some() {
                core.set_fine(&self.gpu, &self.renderer, None)?;
            }
        }
        Ok(())
    }

    /// The fine models' detail (FINE-SKIN-APP): a fine voxel's size on screen in 1080-row
    /// pixels, from the next frame on (levels change by their fades).
    pub fn set_fine_detail(&mut self, detail: crate::voxel::FineDetail) {
        self.fine_config.detail = detail;
    }

    /// How the rigged fine animals draw (FINE-RIG): SKIN's bending voxels or LIVE's posed mesh
    /// voxelised each frame, from the next frame on (each animal in view cross-fades).
    pub fn set_fine_animal_draw(&mut self, draw: crate::voxel::FineAnimalDraw) {
        self.fine_config.animal_draw = draw;
    }

    /// What the free camera's last frame made of FINE-RIG Arm LIVE (`None` until it is built).
    pub fn fine_live_stats(&self) -> Option<cubarium_gpu::wgpu_backend::render_core::LiveStats> {
        self.core.as_ref().and_then(|(core, _)| core.fine_live_stats())
    }

    /// FINE-RIG Arm LIVE: the device's counts of the free camera's last frame (waits).
    pub fn fine_live_counts(&self) -> Result<Option<cubarium_gpu::wgpu_backend::render_core::LiveCounts>> {
        self.core.as_ref().map_or(Ok(None), |(core, _)| core.fine_live_counts(&self.gpu))
    }

    /// A capture's A/B: fine faces as indexed quads (the default) or six vertices each, on
    /// the free camera's core (nothing before it exists).
    pub fn set_fine_indexed(&mut self, on: bool) {
        if let Some((core, _)) = &mut self.core { core.set_fine_indexed(on); }
    }

    /// MODELS-SHADOW, a capture's A/B: the fine models cast their shadow (the default) or not.
    pub fn set_fine_shadows(&mut self, on: bool) {
        self.fine_shadows = on;
    }

    /// FINE-PLANTS: what the fine plants did on the last frame (`None`: none are drawn fine).
    pub fn fine_plant_stats(&self) -> Option<crate::voxel::fine_plants::Stats> {
        self.fine_plants.as_ref().map(|p| p.stats).or_else(|| self.fine_aside_plant_stats())
    }

    /// QUAD-MERGE-2: whether a fine plant is on its way to being drawn as it asks (a model
    /// building or waiting for a frame's put budget, a hand-over under way): the presenter
    /// keeps drawing until none is, so they arrive on a still camera over a paused world too.
    pub fn fine_plants_arriving(&self) -> bool {
        self.fine_plant_stats().is_some_and(|s| s.arriving > 0)
    }

    /// FINE-PLANTS, for captures: this world's volume composed on the GPU as the hosted app's
    /// is ([`Self::open_feed`]), so its plants are the fed instances the fine plants follow.
    pub fn open_gpu_world(&mut self, cfg: &VoxelConfig, world: &cubarium_voxel::Config) -> Result<()> {
        self.open_feed(cfg, world)
    }

    /// FINE-PLANTS, for captures: a fed world's first lists (`world`, `flora`, `fauna` at
    /// frame-clock `now`, the hosted install's), staged; the encoder that goes on from them.
    pub fn feed_whole(&mut self, cfg: &VoxelConfig, world: &World, flora: FloraView<'_>, fauna: FaunaView<'_>, now: f64) -> Result<FedCapture> {
        let view = world.view();
        let mut fields = feed::FieldDelta::default();
        feed::FieldFeed::new(feed::shared_pool()).reset_from(&view, &mut fields);
        let mut encoder = encode::Encoder::new(cfg, self.packer.models.clone().unwrap_or_default())?;
        encoder.set_pool(Some(feed::shared_pool()));
        encoder.set_vine_tiles(self.packer.vine_tiles);
        encoder.set_species_faces(self.packer.species.clone());
        encoder.set_sparse(false);
        let whole = encoder.whole(&view, flora, fauna, fields, now);
        self.feed_styles(&whole);
        self.stage_fed(&view);
        self.stage_lists(Box::new(whole));
        // The core's whole meshes, and the plants, as a fed packet brings them
        // (`PackSide::feed_meshes`): the pack's work, done here.
        let mesh = encoder.mesh_prep(&view, world.config().wrap().wrap_z);
        self.feed_plants_of(&encoder);
        // The meshes' chunk grid, as a split sets it (`split_with`).
        let p = self.renderer.params();
        if let Some(s) = self.split.as_mut() {
            s.meshes.set_grid((p.width, p.height, p.depth), p.wrap_z);
        }
        let mut fed = FedCapture { encoder, mesh, whole_done: None };
        self.feed_meshes_asked(&mut fed);
        self.feed_settle()?;
        Ok(fed)
    }

    /// FINE-PLANTS, for captures: the core's whole meshes, when it asked for them since they
    /// were last given (a core made, or remade), as the pack answers (`PackSide::feed_meshes`).
    pub fn feed_meshes_asked(&mut self, fed: &mut FedCapture) {
        let asked = self.split().map_or(0, |s| s.whole_asked);
        if fed.whole_done.is_none_or(|d| asked > d) {
            fed.whole_done = Some(asked);
            self.put_whole(Box::new(fed.mesh.whole()));
        }
    }

    /// FINE-PLANTS, for captures: `world`, `flora` and `fauna` at frame-clock `now` encoded
    /// (`encoder` from [`Self::feed_whole`]; the terrain never changes) and taken in (the flip
    /// and its compose), the world's weather and columns staged beside them.
    pub fn feed_next(&mut self, fed: &mut FedCapture, world: &World, flora: FloraView<'_>, fauna: FaunaView<'_>, now: f64) -> Result<()> {
        let view = world.view();
        let lists = fed.encoder.encode(&view, flora, fauna, feed::FieldDelta::default(), now);
        self.stage_lists(Box::new(lists));
        self.feed_plants_of(&fed.encoder);
        self.feed_meshes_asked(fed);
        self.stage_fed(&view);
        self.feed_settle()
    }

    fn feed_plants_of(&mut self, encoder: &encode::Encoder) {
        self.packer.fine_bloomcrowns.clear();
        self.packer.fed_plants = Some(Arc::new(encoder.fine_plants(encoder.fine_bloomcrowns())));
    }

    fn feed_settle(&mut self) -> Result<()> {
        self.feed_frame(true)?;
        let mut frames = 0;
        while self.feed_withholds() || self.feed_world.as_ref().is_some_and(|f| f.owed_compose()) {
            self.feed_frame(false)?;
            frames += 1;
            anyhow::ensure!(frames < 256, "the GPU world's load or compose does not end");
        }
        Ok(())
    }

    /// What the free camera's last frame drew of the fine trial (`None`: no fine pass).
    pub fn fine_stats(&self) -> Option<cubarium_gpu::wgpu_backend::render_core::FineStats> {
        self.core.as_ref().and_then(|(core, _)| core.fine_stats())
    }

    /// The animals' layer B after the last frame (captures and logs): the screen pixel its
    /// texel (0, 0) stood for, its size and its bytes (`None`: no render core or no frame yet).
    pub fn layer_b(&self) -> Option<((u32, u32), (u32, u32), u64)> {
        self.core.as_ref().and_then(|(core, _)| core.layer_b())
    }

    /// RS-DRAW: the free camera's last frame's particle pass, the swarms' dots included
    /// (captures and logs; `None`: no render core).
    pub fn particle_stats(&self) -> Option<cubarium_gpu::wgpu_backend::render_core::particles::ParticleStats> {
        self.core.as_ref().map(|(core, _)| core.particle_stats())
    }

    /// RS-DRAW: the rimling pods the renderer holds this frame (captures and logs).
    pub fn pods_held(&self) -> usize {
        self.renderer.pod_book().pods().len()
    }

    /// The device allocator's live and reserved bytes (captures sizing their lab jobs; `None`
    /// where the backend keeps no report).
    pub fn device_bytes(&self) -> Option<(u64, u64)> {
        self.gpu.memory_report().map(|r| (r.allocated, r.reserved))
    }

    /// The device allocator's live allocations by label (captures that find what holds the
    /// memory; `None` where the backend keeps no report).
    pub fn memory_report(&self) -> Option<cubarium_gpu::wgpu_backend::memory::MemoryReport> {
        self.gpu.memory_report()
    }

    /// The fine pass's device bytes (its models, entries and bone rows; `None`: no fine pass).
    pub fn fine_buffer_bytes(&self) -> Option<u64> {
        self.core.as_ref().and_then(|(core, _)| core.fine_buffer_bytes())
    }

    /// The fine trial's settings in force.
    pub fn fine_config(&self) -> &crate::voxel::FineConfig {
        &self.fine_config
    }

    /// DRONE-THIRD: draw the drone at `draw` from the next frame (`None`: not drawn). It is
    /// drawn while the fine animals are, and its model loaded.
    pub fn set_drone(&mut self, draw: Option<DroneDraw>) {
        self.drone_draw = draw;
    }

    /// DRONE-THIRD: the drone's face from the next frame drawn: an image of
    /// [`crate::voxel::drone::FACE_W`] x [`crate::voxel::drone::FACE_H`] RGBA8 pixels, row 0 at
    /// the top ([`crate::voxel::drone::face_rows`]); `None` clears it. `false`: the drone's model
    /// is not loaded (yet), or the image is another size.
    pub fn set_drone_face(&mut self, rgba: Option<&[u8]>) -> bool {
        let Some(d) = &self.drone else { return false };
        match rgba {
            None => {
                self.drone_face = None;
                true
            }
            Some(rgba) => match crate::voxel::drone::face_rows(&d.face, rgba) {
                Some(rows) => {
                    self.drone_face = Some(rows);
                    true
                }
                None => false,
            },
        }
    }

    /// DRONE-THIRD: the last fine frame drew the drone.
    pub fn drone_drawn(&self) -> bool {
        self.drone_drawn
    }

    /// Whether the fine pass's last frame left something moving on a still camera: a level
    /// fading, or a rigged animal walking, grazing or changing clip; DRONE-THIRD: the drone
    /// hovering.
    pub fn fine_animating(&self) -> bool {
        (self.fine_config.enabled || self.buildings.config.enabled)
            && (self.drone_drawn || self.fine_rigged.iter().any(|r| r.driver.animating())
                || self.core.as_ref().and_then(|(core, _)| core.fine_stats()).is_some_and(|s| s.fading > 0))
    }

    fn pose_look(&self) -> cubarium_gpu::fine_pose::PoseLook {
        let c = &self.fine_config;
        cubarium_gpu::fine_pose::PoseLook {
            fade_s: c.clip_fade_s,
            walk_min_bl_s: c.walk_min_bl_s,
            speed_smooth_s: c.speed_smooth_s,
        }
    }

    /// The fine latticevine's frame: its visible copies chosen, their packed meshes uploaded
    /// within the frame's budget, and the draw list and coverage set on the core.
    /// VINE-VRAM: **every vine allocation and upload in a fault scope of its own** (the packed
    /// meshes' buffers and their writes, the copy table grown and written; the table's growth
    /// in a nested scope that keeps the valid table bound). A fault forgets every vine mesh on
    /// the core and in the presenter (plain marks draw meanwhile; they are baked and uploaded
    /// again from the next frame) and is handed back for the caller to charge to the fit. A
    /// refusal by the vine's own caps allocates nothing and is no fault. When the core's vine
    /// allocations are gone for any other reason (a core dropped by the fit and made again),
    /// the presenter forgets what it uploaded before choosing this frame's copies.
    fn prepare_vines(&mut self, view: &cubarium_gpu::wgpu_backend::render_core::CoreView,
                     size: (u32,u32), look: cubarium_gpu::wgpu_backend::render_core::CoreLook) -> Option<cubarium_gpu::wgpu_backend::memory::GpuFault> {
        // VINE-ASIDE: with the lister, a pick of exactly this camera, waited for.
        if self.vine_aside.is_some() {
            return self.vines_aside(view, size, look, true);
        }
        let frame = self.vine_frame(view, size, look)?;
        self.upload_vines(&frame, None)
    }

    fn vine_frame(&mut self, view: &cubarium_gpu::wgpu_backend::render_core::CoreView,
                  size: (u32,u32), look: cubarium_gpu::wgpu_backend::render_core::CoreLook) -> Option<VineFrame> {
        let (core, _) = self.core.as_mut()?;
        let epoch = core.vine_epoch();
        if epoch != self.vine_epoch {
            if self.vine_epoch.is_some() { self.vine_presenter.forget_device(); }
            self.vine_epoch = epoch;
        }
        let lod = cubarium_gpu::fine::LodLook {target_px: self.fine_config.target_px(size.1), ..Default::default()};
        let now = self.presenter_now.unwrap_or_else(Instant::now).saturating_duration_since(self.opened).as_secs_f64();
        let limits = look.vine_limits.filter(|_| look.stamped && look.plan.amount == 0.);
        let view = core.vine_view(view,look);
        // PRESENTER-LEAN: a settled choice asked again for the same inputs (a still camera on
        // the same world version) keeps the core's vine draws as they are: no scan, no table.
        if self.vine_presenter.keep(self.packer.vine_source.as_ref(), &view, size, lod, limits) {
            // VINE-PREP: the meter's set counts are this picture's: none.
            core.idle_vine_meter();
            return None;
        }
        Some(VineFrame { source: self.packer.vine_source.clone(), view, size, lod, now, limits })
    }

    fn upload_vines(&mut self, frame: &VineFrame, planned: Option<PlannedVines>)
                    -> Option<cubarium_gpu::wgpu_backend::memory::GpuFault> {
        let (core, _) = self.core.as_mut()?;
        let scope = self.gpu.fault_scope();
        let select_at = Instant::now();
        let (picked, helper) = match planned {
            Some(PlannedVines { picked, uploads, elapsed }) => {
                if !core.apply_vine_uploads(&self.gpu, uploads) {
                    let fault = scope.end();
                    self.discard_vines();
                    return fault;
                }
                (picked, elapsed)
            }
            None => {
                if let Some((_, bytes)) = frame.limits { core.begin_vine_uploads(bytes); }
                let upload = |faces: &_, budget| core.upload_vine(&self.gpu, faces, budget);
                (self.vine_presenter.frame(frame.source.as_ref(), &frame.view, frame.size,
                    frame.lod, frame.now, frame.limits, upload), Duration::ZERO)
            }
        };
        let set_at = Instant::now();
        // VINE-PICK: only the copies that changed, and the meshes let go.
        let table = core.change_vine_draws(&self.gpu,picked.changes,picked.released);
        self.vine_presenter.counts.select_ms = (helper + (set_at - select_at)).as_secs_f32() * 1e3;
        self.vine_presenter.counts.set_ms = set_at.elapsed().as_secs_f32() * 1e3;
        let fault = scope.end();
        let table = match (fault, table) {
            (None, Ok(table)) => table,
            (Some(fault), _) | (None, Err(fault)) => {
                self.discard_vines();
                return Some(fault);
            }
        };
        let c = &mut self.vine_presenter.counts;
        c.table_bytes = table;
        c.peak_total_bytes = c.peak_total_bytes.max(c.upload_bytes + table);
        c.peak_total_writes = c.peak_total_writes.max(c.upload_writes + u32::from(table != 0));
        None
    }

    /// A failed upload or an abandoned selection breaks the correspondence between the
    /// presenter's records and the core's draws. Start both afresh on the next picture.
    fn discard_vines(&mut self) {
        self.forget_vines();
        if let Some((core, _)) = &mut self.core {
            core.forget_vines();
            self.vine_epoch = core.vine_epoch();
        }
    }

    /// VINE-VRAM: the core's vine meshes are gone with it (a core dropped by the fit): the
    /// presenter forgets them now; the next core's are new ([`RenderCore::vine_epoch`]).
    fn forget_vines(&mut self) {
        self.vine_presenter.forget_device();
        // VINE-ASIDE: every pick asked before is void; the lister's presenter forgets with
        // the next job.
        if let Some(a) = &mut self.vine_aside { a.bump(); }
        self.vine_epoch = None;
    }

    fn prepare_fine(&mut self, size: (u32, u32), view: &cubarium_gpu::wgpu_backend::render_core::CoreView) -> Result<()> {
        self.prepare_fine_with_scan(size, view, None)
    }

    /// A fine plant tracker over `source` with the config's slots, threads, cache, budget and
    /// glow (each new set of fine models, and ASIDE-STALL's tracker made afresh).
    fn new_fine_plants(&self, source: Arc<crate::voxel::fine_plants::Source>) -> crate::voxel::fine_plants::FinePlants {
        let c = &self.fine_config;
        let mut fp = crate::voxel::fine_plants::FinePlants::new(source, c.plant_slots.max(1) as usize, c.plant_build_threads.max(1) as usize, c.plant_cache_mb as usize, self.fine_plant_timing);
        fp.set_budget((f64::from(c.plant_put_mb.max(0.0)) * 1048576.0) as usize, f64::from(c.plant_first_build_s));
        fp.set_glow_haze(crate::voxel::fine_plants::glow_haze_of(c));
        fp
    }

    fn prepare_fine_with_scan(
        &mut self, size: (u32, u32), view: &cubarium_gpu::wgpu_backend::render_core::CoreView, mut scan: Option<PlantScan>,
    ) -> Result<()> {
        use cubarium_gpu::wgpu_backend::render_core::FineScene;
        // FINE-ASIDE: a fine lister that failed (and took the static books) is given up; the
        // pass is made afresh on this thread below.
        self.fine_aside_check();
        let Some((core, _)) = &mut self.core else { return Ok(()) };
        let animals_on = self.fine_config.enabled;
        self.drone_drawn = false;
        let buildings_on = self.buildings.config.enabled;
        // COVER-WIRE: the newest cover build, when one came in (its paint owed to the core
        // with its models), and the next started from the packer's faces.
        let cover_log = std::env::var_os("CUBARIUM_COVER_LOG").is_some_and(|v| v == "1");
        let mut lap = Instant::now();
        let mut laps = FineLaps::default();
        let mut tick = |at: &mut f64| { let now = Instant::now(); *at += (now - lap).as_secs_f64() * 1e3; lap = now; };
        let world = core.world_size();
        if let Some(built) = self.cover.poll(self.packer.cover_faces.as_ref(), Some(world)) {
            laps.took = true;
            // The first build of a session is said; `CUBARIUM_COVER_LOG=1` says every one.
            if !self.cover_scene.active() || cover_log {
                eprintln!("cubarium: cover looks: {} ({} bricks built, {} kept)", built.summary(), built.rebuilt, built.reused);
            }
            self.cover_scene.take(built);
        }
        tick(&mut laps.poll_ms);
        // With the switch off the packer carries no faces and nothing here runs.
        let cover_on = self.packer.cover_faces.is_some() || self.cover_scene.active();
        if !animals_on {
            for r in &mut self.fine_rigged { r.driver.reset(); }
        }
        if !animals_on && !buildings_on && !cover_on {
            if core.fine_stats().is_some() { core.set_fine(&self.gpu, &self.renderer, None)?; }
            self.buildings.hidden.clear();
            return Ok(());
        }
        // MODELS-WORLD: the buildings' candidates load on a thread of their own, once; until
        // they are in (or if they cannot be) the buildings keep today's picture.
        if buildings_on {
            self.buildings.start(self.fine_voxel_m);
            self.buildings.poll();
        }
        if animals_on && self.fine_models.is_none() && self.fine_unavailable.is_none() {
            use cubarium_voxel_fauna::Founder;
            self.fine_species.clear();
            self.fine_rigged.clear();
            self.fine_plant_model = None;
            self.fine_plants = None;
            self.fine_plant_source = None;
            self.fine_live = None;
            // FINE-ON (Wrysk 2026-10-25: the app draws them by default): models this checkout
            // lacks (tracked game files under assets/, so only a broken checkout) leave the
            // animals as they were, said once, rather than failing the frame. FINE-PLANTS: the
            // plants' models are the fine plants' slots below, not one stand-in model.
            let mut models: Vec<cubarium_gpu::fine::Model> = Vec::new();
            // A species without a loaded fine rig keeps its true-size baked coarse figure.
            let p = self.renderer.params();
            let wrap = [Some(p.width as f32), p.wrap_z.then_some(p.depth as f32)];
            let unit_m = self.fine_voxel_m as f32;
            let FineAssets { rigs, drone, source, plants } = *self.fine_assets.take().unwrap_or_else(||
                FineAssets::read(&self.fine_config, self.fine_voxel_m, self.fine_emission));
            for (name, loaded) in crate::voxel::fine::finish_rigs(rigs, &self.fine_config) {
                let l = match loaded {
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("cubarium: the {name}'s fine rig is unavailable, drawing it without: {e:#}");
                        continue;
                    }
                };
                let model = models.len();
                models.push(l.model);
                self.fine_species.push((l.founder, model));
                let driver = cubarium_gpu::fine_pose::PoseDriver::with_clips(&l.rig, unit_m, wrap, &l.clips);
                // VEILHOUND-FINE, VH-AGES: its age stages' chains, after its own; a missing one
                // leaves its bodies on the stage before (the young rig before the first), said once.
                for e in &l.stage_errors {
                    eprintln!("cubarium: one of the {name}'s age-stage fine rigs is unavailable, drawing its bodies of that age from the stage before: {e:#}");
                }
                let stages = l.stages.into_iter().map(|(m, from)| {
                    models.push(m);
                    (models.len() - 1, from)
                }).collect();
                // RS-DRAW: its landed bodies' chain, after those; a missing one leaves them on
                // the flying mesh, folded, said once.
                if let Some(e) = &l.perched_error {
                    eprintln!("cubarium: the {name}'s perched fine rig is unavailable, drawing its landed bodies from the flying rig: {e:#}");
                }
                let perched = l.perched.map(|p| {
                    models.push(p.model);
                    (models.len() - 1, Arc::new(p.fix))
                });
                // LIVE draws the frondgrazer's mesh (its frame unshifted) alone; other
                // species keep SKIN.
                if l.founder == Founder::Browser && l.offset == [0.0; 3] {
                    self.fine_live = Some(cubarium_gpu::wgpu_backend::render_core::FineLive { model, rig: Arc::new(l.rig), unit_m });
                }
                // BODY-DRAW: one of its lineage's bodies draws only the bodies given it, its model.
                let body = l.body.map(|(index, count)| FineBody { index, count, model });
                self.fine_rigged.push(FineRigged { founder: l.founder, offset: l.offset, driver, tints: l.tints, stages, upright_intents: l.upright_intents, perched, body });
            }
            // DRONE-THIRD: the drone's chain after the animals' (drawn only in the drone's
            // third-person view); a missing one leaves that view without it, said once.
            self.drone = match drone {
                Ok(d) => {
                    models.push(d.model);
                    Some(FineDrone { model: models.len() - 1, rig: d.rig, face: d.face })
                }
                Err(e) => {
                    eprintln!("cubarium: the drone's fine model is unavailable, the third-person drone view draws none: {e:#}");
                    None
                }
            };
            // FINE-PLANTS: the plants' slots after the animals' models, empty until a plant's
            // model is built and put in one; a species with no models on disk keeps its coarse
            // models, said once.
            let source = Arc::new(source.with_coarse(self.packer.models.clone()));
            self.fine_plant_species = plants.into_iter().filter_map(|(s, result)| {
                match result {
                    Ok(()) => Some(s),
                    Err(e) => {
                        eprintln!("cubarium: the {}'s fine models are unavailable, drawing it coarse: {e:#}", s.name());
                        None
                    }
                }
            }).collect();
            self.fine_plant_per = source.per_world().max(1);
            if !self.fine_plant_species.is_empty() {
                let slots = self.fine_config.plant_slots.max(1) as usize;
                self.fine_plant_model = Some(models.len());
                models.extend((0..slots).map(|k| cubarium_gpu::fine::Model {
                    name: format!("plant slot {k}"), finest: 1.0, rigged: false, levels: Default::default(), palette: Vec::new(), centre: [0.0; 3], radius: 0.0, top: 0.0,
                }));
                self.fine_plant_source = Some(source.clone());
                self.fine_plants = Some(self.new_fine_plants(source));
            }
            if models.is_empty() {
                self.fine_unavailable = Some("no fine models or rigs loaded".into());
            } else {
                self.fine_models = Some(models);
            }
            // FINE-ASIDE: the plant tracker steps with the static list (on the lister).
            if let Some(state) = &self.fine_aside.link {
                state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).set_plants(self.fine_plants.take());
            }
        }
        // The scene's models: the animals' and the bloomcrown's (when they loaded), then every
        // building candidate. The buildings arriving later replace the pass's models in place.
        let animal_models = self.fine_models.as_ref().map_or(0, Vec::len);
        let building_models = self.buildings.lib.as_ref().map_or(0, |l| l.models.len());
        let head = animal_models + building_models;
        // FINE-ASIDE: the static list made on the lister: a fresh pass (or one made before the
        // switch) takes the link.
        let aside = self.fine_aside.link.is_some();
        let link = if aside && !self.core.as_ref().is_some_and(|(c, _)| c.fine_aside_on()) { self.fine_link() } else { None };
        let Some((core, _)) = &mut self.core else { return Ok(()) };
        let fresh_pass = core.fine_stats().is_none();
        // FINE-ASIDE: a cover put the lister found no room for: the whole list next.
        if aside && !core.take_fine_put_failures().is_empty() {
            self.cover_scene.base = None;
        }
        // COVER-WIRE: the cover bricks' models follow the animals' and the buildings'. The
        // whole list goes up on a fresh pass, or when the models before them moved (or a put
        // did not fit); otherwise the bricks a build changed are put in place, a few megabytes
        // a frame.
        let cover_whole = cover_on && (fresh_pass || self.cover_scene.base != Some(head)
            || core.fine_model_count().unwrap_or(0) != head + self.cover_scene.count);
        let cover_models: Vec<Arc<cubarium_gpu::fine::Model>> = if cover_whole { self.cover_scene.whole(head) } else { Vec::new() };
        let cover_room = (cover_models.iter().flat_map(|m| &m.levels).map(|l| l.bytes()).sum::<usize>() as u64 / 2).max(32 << 20);
        let scene_models = || -> Vec<cubarium_gpu::fine::Model> {
            let mut m = self.fine_models.clone().unwrap_or_default();
            if let Some(lib) = &self.buildings.lib {
                m.extend(lib.models.iter().cloned());
            }
            m.extend(cover_models.iter().map(|b| (**b).clone()));
            m
        };
        let upload_at = Instant::now();
        tick(&mut laps.load_ms);
        if cover_on && (self.cover_scene.paint_owed || fresh_pass) {
            // The ground paint lives with the core's fine sun table: set with each build, and
            // again on a pass made afresh (a core made again). The meadow's wind follows the
            // weather (`None`), its relief layered, as in the accepted films.
            // FINE-SPIKE: packed on the build's thread when it was for this world.
            match &self.cover_scene.ground {
                Some(g) if g.world == core.world_size() => core.set_ground_words(&self.gpu, g, None, true)?,
                _ => core.set_ground(&self.gpu, &self.cover_scene.flat, &self.cover_scene.quarters, None, true)?,
            }
            self.cover_scene.paint_owed = false;
        }
        tick(&mut laps.ground_ms);
        // FINE-PLANTS: whether the pass's whole list went up this frame (its plant slots then
        // hold nothing until their models are put again, below).
        let whole_set = fresh_pass || cover_whole || core.fine_model_count().unwrap_or(0) != head + self.cover_scene.count;
        if fresh_pass {
            // With the cover on, the list goes up once, with the room its bricks' puts use.
            core.set_fine(&self.gpu, &self.renderer, Some(FineScene {
                models: if cover_on { Vec::new() } else { scene_models() }, live: self.fine_live.clone(), ..FineScene::default()
            }))?;
            if cover_on {
                core.set_fine_models_with_room(&self.gpu, scene_models(), cover_room)?;
            }
            // A fresh pass: the next frame starts every body afresh, at rest.
            for r in &mut self.fine_rigged { r.driver.reset(); }
        } else if cover_whole || core.fine_model_count().unwrap_or(0) != head + self.cover_scene.count {
            if cover_on {
                core.set_fine_models_with_room(&self.gpu, scene_models(), cover_room)?;
            } else {
                core.set_fine_models(&self.gpu, scene_models())?;
            }
            // The animals' models came or went before the buildings': every index moved, so
            // nothing fades from a model that is now another's.
            if self.buildings.offset != animal_models {
                core.forget_fine_levels();
            }
        } else if cover_on {
            tick(&mut laps.lists_ms);
            for (slot, model) in self.cover_scene.puts(COVER_PUT_BYTES) {
                laps.puts += 1;
                laps.put_bytes += model.levels.iter().map(cubarium_gpu::fine::Level::bytes).sum::<usize>();
                if !core.put_fine_model(&self.gpu, head + slot, (*model).clone())? {
                    // No room even grown (the device's limits; PIC-FINE: a brick that outgrows its
                    // slots takes freed ones or grows the buffers on the device): the whole list
                    // goes up next frame.
                    self.cover_scene.base = None;
                    break;
                }
            }
        }
        if let Some(link) = link {
            core.set_fine_link(&self.gpu, Some(link));
        }
        if laps.puts > 0 { tick(&mut laps.puts_ms) } else { tick(&mut laps.lists_ms) }
        if cover_log && (cover_whole || self.cover_scene.owed() > 0) {
            eprintln!("cubarium: cover looks: {} on the presenter in {:.1} ms ({} owed, {:.1} MB put so far)",
                if cover_whole { "the whole fine list set" } else { "bricks put" }, upload_at.elapsed().as_secs_f64() * 1e3,
                self.cover_scene.owed(), self.cover_scene.put_bytes as f64 / 1e6);
        }
        self.buildings.offset = animal_models;
        core.set_fine_appear(self.buildings.config.ease_s);
        // LIVE-WARM: LIVE's pipelines compile in the background as soon as a rig is loaded and
        // the fine pass is on, whatever the style (no device memory to speak of). LIVE-WARM-2:
        // the arm's buffers (~122 MiB) and the rig's upload are made on a warm-up thread too,
        // once LIVE is first asked for, so a session that stays SKIN holds none of it. Until
        // the arm is handed, a switch to LIVE keeps drawing SKIN, then cross-fades (the first
        // switch stalled 0.74 s on the frame, then 20 ms with the pipelines ahead).
        if animals_on && core.fine_wants_live_arm() {
            let pipes = warm::live_for(&self.gpu, &self.renderer);
            let asked = crate::voxel::fine::style(&self.fine_config) == cubarium_gpu::fine::FineStyle::Live;
            let mut arm = None;
            match (&self.fine_live_arm, pipes, &self.fine_live) {
                (Some(slot), _, _) => {
                    // Still being made, or failed (kept: the animals stay SKIN, never rebuilt
                    // a frame); once made it is taken, and one made for another world is
                    // dropped, so the pass asks again.
                    if let Some(made) = warm::take_live_arm(slot) {
                        self.fine_live_arm = None;
                        arm = Some(made).filter(|a| a.fits(&self.gpu, &self.renderer));
                    }
                }
                (None, Some(pipes), Some(src)) if asked => {
                    self.fine_live_arm = Some(warm::live_arm(&self.gpu, pipes, src.rig.clone(), src.unit_m));
                }
                _ => {}
            }
            core.set_fine_live_arm(arm);
        }
        tick(&mut laps.live_ms);
        let at = self.presenter_now.unwrap_or_else(Instant::now);
        let now = at.saturating_duration_since(self.fine_started).as_secs_f64();
        let look = self.pose_look();
        let mut rows = Vec::new();
        let animals = if animals_on && self.fine_models.is_some() {
            pose_fine_animals_at(&mut self.fine_rigged, &self.fine_species, &self.packer.fine_animals, &self.fine_seen, &self.fine_heights, now, &look, &mut rows)
        } else {
            Vec::new()
        };
        tick(&mut laps.animals_ms);
        // RF-SWITCH: where the plant pass draws the GPU world's instances, the tips the fine
        // pass reads are its per-slot planes: a fine plant is indexed by its instance slot.
        // RF-SWITCH 4b: a fed pack sends them so (the encoder's slots, no plant tracker).
        let by_slot = self.feed_world.as_ref().filter(|_| self.core.as_ref().is_some_and(|(c, _)| c.feeds_life()));
        // RF-SWITCH 4b: a fine plant is drawn once. Where the plant pass will not cull this
        // view (the cull off, or more laps than it lists) it draws every cell, the fine
        // plants' too: the fine pass then draws none.
        let culls = self.core.as_ref().is_some_and(|(c, _)| c.culls_life(view));
        // FINE-PLANTS: the plants step and their models go up before their instances. Where
        // the fine pass draws no plants this view (the plant pass draws every cell), the
        // plants hold as they are: nothing of theirs is drawn, and nothing has gone.
        let plants_on = animals_on && self.fine_models.is_some() && !(by_slot.is_some() && !culls);
        // QUAD-MERGE-2: plants not stepped this frame owe nothing (their last count is stale).
        if let Some(fp) = self.fine_plants.as_mut() {
            if whole_set { fp.reset_uploads(); }
            if !plants_on { fp.stats.arriving = 0; }
        }
        let grown = if let (Some(fp), Some(first)) = (self.fine_plants.as_mut(), self.fine_plant_model)
            && plants_on
        {
            // Only the encoder supplies FineDraw (the stamped tracker's slots are all
            // coarse). Borrow its list intact unless some draws or assets are missing.
            let list = by_slot.and_then(|f| f.fine_plants.as_ref())
                .map(|fed| fp.filter_feed(fed, &self.fine_plant_species))
                .unwrap_or_default();
            laps.plant_slots = list.len();
            tick(&mut laps.plant_filter_ms);
            fp.set_timing(self.fine_plant_timing);
            fp.observe_matched(&list, now, scan.as_mut().and_then(|s| s.matched.take()));
            tick(&mut laps.plant_step_ms);
            laps.plant_observe_ms = laps.plant_step_ms;
            // Only the newly observed list knows which rows already draw fine.
            // A scan belongs to this picture and to one exact filtered publication.
            let early = scan.and_then(|s| s.finish(&list, &fp.fine_lookup(), PLANT_FINE_ENTRIES));
            let (selected, count) = early.unwrap_or_else(|| {
                let p = self.renderer.params();
                let world = (p.width as f32, p.depth as f32, p.wrap_z);
                let near = plant_near_rule(view, size, self.fine_config.target_px(size.1), self.fine_plant_per, world);
                let dist2 = plant_distance(view, world);
                plant_selection(&list, &near, &fp.fine_lookup(), &dist2, PLANT_FINE_ENTRIES, self.pose_pool.as_deref())
            });
            laps.plant_admitted = count;
            tick(&mut laps.plant_budget_ms);
            fp.step_observed(now, &selected);
            tick(&mut laps.plant_step_ms);
            if let Some((core, _)) = &mut self.core {
                core.set_fine_plant_timing(self.fine_plant_timing.pass());
                let waiting = fp.waiting_for_room();
                for (slot, model) in fp.puts(false) {
                    laps.plant_puts += 1;
                    laps.plant_put_bytes += model.levels.iter().map(cubarium_gpu::fine::Level::bytes).sum::<usize>();
                    if !core.put_fine_model(&self.gpu, first + slot, model)? {
                        fp.put_failed(slot);
                    }
                }
                if !waiting && fp.waiting_for_room() {
                    eprintln!("cubarium: some fine plant models found no room on the device, drawing them coarse until they fit");
                }
            }
            tick(&mut laps.plant_puts_ms);
            // FINE-PLANTS-2: a glowcap's candle, on the clock the coarse caps' emit gains take.
            let glow = fine_glow(self.packer.candle, self.clock_s);
            Some((fp, first, glow))
        } else {
            tick(&mut laps.plant_filter_ms);
            None
        };
        // FINE-ASIDE: the plants step on the lister with the static list; their timing goes
        // with it, and their publication with this picture's inputs.
        let fed = if aside && plants_on { by_slot.and_then(|f| f.fine_plants.clone()) } else { None };
        if aside && plants_on && let Some((core, _)) = &mut self.core {
            core.set_fine_plant_timing(self.fine_plant_timing.pass());
        }
        let tints = fine_tints(&self.fine_rigged, &self.packer.fine_animals, self.fine_config.pigment_override);
        let animals: Vec<_> = animals.into_iter().map(|(id, m, pose)| (id, m, pose, tints.get(&id).copied().unwrap_or(0))).collect();
        let mut instances = crate::voxel::fine::instances(&crate::voxel::FineConfig { enabled: true, ..self.fine_config.clone() }, &animals, &[], None, self.fine_exponent);
        // Leave room for the rest of the scene before writing the stands, so appending
        // the drone, buildings and resident cover bricks cannot move the whole forest.
        let cover = self.cover_scene.iter_instances(head);
        let buildings = if buildings_on && self.buildings.lib.is_some() { self.buildings.standing.len() } else { 0 };
        let drone = usize::from(animals_on && self.drone.is_some() && self.drone_draw.is_some());
        let stands = grown.as_ref().map_or(0, |(fp, _, _)| fp.draw_count());
        instances.reserve(stands + drone + buildings + cover.len());
        if let Some((fp, first, glow)) = grown {
            tick(&mut laps.instances_ms);
            let start = instances.len();
            fp.append_instances(&mut instances, first, self.fine_exponent, self.fine_turn, now, glow);
            laps.plant_instances = instances.len() - start;
            tick(&mut laps.plant_instances_ms);
        }
        laps.plants_ms = laps.plant_filter_ms + laps.plant_budget_ms + laps.plant_step_ms
            + laps.plant_puts_ms + laps.plant_instances_ms;
        // DRONE-THIRD: the drone, hovering in its rest clip where the view asks, its face's rows
        // put each frame it is drawn (a few kilobytes; a whole list set again keeps them too).
        self.drone_drawn = false;
        if let (Some(d), Some(draw), true) = (&self.drone, self.drone_draw, animals_on) {
            let bones = d.rig.bones.len();
            let clip = d.rig.clip(crate::voxel::drone::HOVER_CLIP);
            let first = rows.len() as u32;
            rows.extend(clip.map_or_else(|| vec![cubarium_gpu::frig::IDENTITY; bones], |c| c.rows_at(now, bones, self.fine_voxel_m as f32)));
            let bob = DRONE_BOB_VOXELS * (std::f64::consts::TAU * now / DRONE_BOB_S).sin() as f32;
            instances.push(cubarium_gpu::wgpu_backend::render_core::FineInstance {
                key: DRONE_KEY,
                model: d.model,
                place: cubarium_gpu::wgpu_backend::render_core::FinePlace::Posed {
                    pos: [draw.pos[0], draw.pos[1] + bob, draw.pos[2]],
                    heading: draw.yaw_deg.to_radians(),
                    first,
                    count: bones as u32,
                },
            });
            if let Some((core, _)) = &mut self.core {
                let clear;
                let face = match &self.drone_face {
                    Some(rows) => rows.as_slice(),
                    None => {
                        clear = vec![d.face.glass; (d.face.size[0] * d.face.size[1]) as usize];
                        clear.as_slice()
                    }
                };
                core.put_fine_colours(&self.gpu, d.model, d.face.first as usize, face);
            }
            self.drone_drawn = true;
        }
        // MODELS-WORLD: each standing building as its subject's candidate, after the animals'.
        self.buildings.hidden.clear();
        // FINE-ASIDE: the buildings and cover bricks go with the static list's inputs.
        let mut static_buildings = Vec::new();
        if let Some(lib) = self.buildings.lib.clone() {
            let (list, hidden) = crate::voxel::buildings::instances(&self.buildings.standing, &lib, &self.buildings.config, animal_models);
            self.buildings.missing(&lib);
            if aside { static_buildings = list } else { instances.extend(list) }
            self.buildings.hidden = hidden;
        }
        tick(&mut laps.instances_ms);
        // COVER-WIRE: each cover brick, its model after the animals' and the buildings'.
        let static_cover: Vec<_> = if aside { cover.collect() } else {
            instances.extend(cover);
            Vec::new()
        };
        tick(&mut laps.cover_instances_ms);
        if aside {
            let p = self.renderer.params();
            let inputs = fine_aside::StaticInputs {
                fed, species: self.fine_plant_species.clone(), plants_on, first: self.fine_plant_model, now, view: *view, size,
                target_px: self.fine_config.target_px(size.1), per: self.fine_plant_per, world: (p.width as f32, p.depth as f32, p.wrap_z),
                timing: self.fine_plant_timing, exponent: self.fine_exponent, turn: self.fine_turn, candle: self.packer.candle,
                clock_s: self.clock_s, buildings: static_buildings, cover: static_cover,
            };
            self.fine_aside_inputs(inputs);
        }
        let Some((core, _)) = &mut self.core else { return Ok(()) };
        core.set_fine_instances(instances, cubarium_gpu::fine::LodLook {
            target_px: self.fine_config.target_px(size.1), ..Default::default()
        }, None);
        core.set_fine_poses(rows);
        core.set_fine_shadows(self.fine_shadows);
        core.set_fine_style(crate::voxel::fine::style(&self.fine_config));
        core.set_fine_clock(now);
        // WIND-PAUSE: the meadow's wind on its own clock, held while the world is paused; the
        // animals and the fine pass's fades stay on the presenter's.
        core.set_meadow_clock(self.meadow.at(at));
        tick(&mut laps.set_ms);
        self.fine_laps = laps;
        Ok(())
    }

    /// WIND-PAUSE: the world runs or is paused, now (the presenter's clock): the meadow wind
    /// holds while it is paused and goes on from there when it runs.
    pub fn set_world_running(&mut self, running: bool) {
        let at = self.presenter_now.unwrap_or_else(Instant::now);
        self.meadow.set_running(running, at);
    }

    /// WIND-PAUSE: a world just installed starts the meadow wind at zero, held if it opened
    /// paused, so a paused world's grass is drawn the same however it got there.
    pub fn restart_meadow(&mut self, running: bool) {
        let at = self.presenter_now.unwrap_or_else(Instant::now);
        self.meadow = super::meadow_clock::MeadowClock::start(running, at);
    }

    /// WIND-PAUSE: the meadow wind's clock (seconds) now.
    pub fn meadow_seconds(&self) -> f64 {
        self.meadow.at(self.presenter_now.unwrap_or_else(Instant::now))
    }

    /// The CPU-side cells the volume is uploaded from (the pack's master, the volume's
    /// texture order): what a render core's meshes are built from
    /// ([`cubarium_gpu::wgpu_backend::render_core::RenderCore::sync_meshes`]).
    pub fn cells(&self) -> &[VoxelTexel] {
        &self.packer.delta.master
    }

    /// Whether this sink's render core is built (its first free frame has been drawn).
    pub fn core_built(&self) -> bool {
        self.core.is_some()
    }

    /// The device and the renderer, for a pass over the same world inputs: the render core
    /// (`cubarium_gpu::wgpu_backend::render_core`) draws them from a free camera.
    pub fn renderer_parts(&self) -> (&Gpu, &VoxelRenderer) {
        (&self.gpu, &self.renderer)
    }

    /// The renderer, for a capture that drives it directly (synthetic particle packets).
    pub fn renderer_mut(&mut self) -> &mut VoxelRenderer {
        &mut self.renderer
    }

    pub fn params(&self) -> VoxelParams {
        self.renderer.params()
    }

    /// The last rendered world raster as `w · h · 4` sRGB RGBA — the same bytes the
    /// `_SRGB` attachment wrote, directly comparable with `Canvas::encode_raster`'s RGB8.
    /// Run the presenter's frame clock (the film's easing and the foliage cross-fades) on
    /// `now` instead of the wall clock; `None` goes back to it. A capture that stages its
    /// own frames passes each frame's time, so the fades play at real speed in the video.
    pub fn set_presenter_clock(&mut self, now: Option<Instant>) {
        self.packer.set_film_now(now);
        self.presenter_now = now;
    }

    pub fn read_raster(&self) -> Result<Vec<u8>> {
        self.renderer.read_raster(&self.gpu)
    }

    /// FINE-VOXEL trial: the plant pass leaves `species` out from the next pack on (`None`:
    /// every species drawn, the default). Its cells stay in the volume, so it still shades.
    pub fn set_hidden_plant_species(&mut self, species: Option<cubarium_voxel_flora::Species>) {
        if let Some(t) = self.packer.plants.as_mut() {
            t.set_hidden(species);
        }
    }

    /// FINE-VOXEL trial: the plants of the last pack's plant list (empty unless plants are
    /// drawn as models).
    pub fn plant_slots(&self) -> Vec<PlantSlot> {
        self.packer.plants.as_ref().map_or_else(Vec::new, |t| t.slots())
    }

    /// The look the next frame draws, and the ground fog's floor (voxels up): what a
    /// capture logs to follow the weather frame by frame.
    pub fn look(&self) -> (cubarium_gpu::weather::Look, f32) {
        (self.renderer.look(), self.renderer.fog_floor())
    }

    /// Turn the picture `x` raster columns round the ring (the hosted view's pan).
    pub fn set_view_x(&mut self, x: i32) {
        self.renderer.set_view_x(x);
    }



    /// Pack one tick's world into the renderer's staging buffer. Call it whenever the
    /// world or the plant layer has moved — a tick, or a stdin command that changed a
    /// cell — and not per frame: a frame is one draw over whatever was last staged.
    ///
    /// Returns false when the renderer had no staging buffer free — the GPU is still
    /// reading every one of them. **The world is then still owed a pack**: the caller
    /// keeps its `moved` flag and tries again next frame, which is a tick-stale picture
    /// rather than a wrong one. Nothing is rebuilt in that case, so a refused pack costs
    /// nothing but the check. In the lit tier a pack is also refused between
    /// [`VoxelGpuSink::founded`] and the arrival of the world's sky plane, while the
    /// founding frame goes on.
    pub fn stage_world(&mut self, world: &World, flora: &Flora, fauna: &Fauna) -> bool {
        self.stage_view(&world.view(), flora.view(), fauna.view())
    }

    /// [`VoxelGpuSink::stage_world`] from views: what a tool drawing a posed flora (its
    /// stands' moisture or parcel set by hand) stages.
    pub fn stage_view(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
    ) -> bool {
        // GROUNDCOVER-4: a live view's field drawn as tufts among its stands.
        let mut tufts = std::mem::take(&mut self.tufts);
        let flora = tufts.view(flora, view.config.width, view.config.depth);
        let (stager, _) = self.stager();
        let staged = stager.stage(view, flora, fauna, Hint::default());
        self.tufts = tufts;
        staged
    }

    /// [`VoxelGpuSink::stage_world`] from a [`PackSnapshot`] of the world (H3): the same
    /// pack, of the tick the snapshot was taken at, with the snapshot's pore-water window
    /// ([`snapshot`]). Taking the same snapshot again after a refusal is safe.
    pub fn stage_snapshot(&mut self, snap: &mut PackSnapshot) -> bool {
        let (stager, mirror) = self.stager();
        stage_snapshot_with(stager, mirror, snap)
    }

    /// [`VoxelGpuSink::stage_snapshot`] on a thread of its own while `beside` runs on this
    /// one, returning both results: the run loop steps the next tick beside the pack of
    /// the last, so a tick costs the longer of the two rather than their sum. The target
    /// (a window, tied to this thread) is never touched by the pack.
    pub fn stage_snapshot_beside<R>(&mut self, snap: &mut PackSnapshot, beside: impl FnOnce() -> R) -> (bool, R) {
        let (stager, mirror) = self.stager();
        let (staged, phases, r) = std::thread::scope(|scope| {
            let pack = std::thread::Builder::new()
                .name("cubarium-pack".into())
                .spawn_scoped(scope, move || {
                    let staged = stage_snapshot_with(stager, mirror, snap);
                    (staged, super::pack_timer::phases())
                })
                .expect("spawning the pack's thread");
            let r = beside();
            match pack.join() {
                Ok((staged, phases)) => (staged, phases, r),
                Err(e) => std::panic::resume_unwind(e),
            }
        });
        self.last_phases = phases;
        (staged, r)
    }

    /// The parts of this sink a pack writes, and the snapshot mirror: everything but the
    /// target, so a pack can run on another thread.
    fn stager(&mut self) -> (Stager<'_>, &mut Mirror) {
        (
            Stager {
                renderer: &mut self.renderer,
                packer: &mut self.packer,
                sunvis: &mut self.sunvis,
                figure_track: &mut self.figure_track,
                tops: &mut self.tops,
                founding_sky: &mut self.founding_sky,
                awaiting_light: &mut self.awaiting_light,
                sky_fade: (self.sky_fade_s, &mut self.sky_fade),
                presenter_now: self.presenter_now,
                drawn: self.frames > 0,
                figure_tick: &mut self.figure_tick,
                packs_skipped: &mut self.packs_skipped,
                ticks_staged: &mut self.ticks_staged,
                pack_ms: &mut self.pack_ms,
                last_pack_ms: &mut self.last_pack_ms,
                staged_tick: &mut self.staged_tick,
                clock_s: self.clock_s,
                weather_preview: self.weather_preview.is_some(),
                force_rain: self.force_rain,
                marks: self.feed_world.as_ref().map(|f| f.mark_styles()),
            },
            &mut self.mirror,
        )
    }

    /// **Pack beside the step** (H3, `cubarium voxel --sink gpu`): from now on the run loop
    /// takes a snapshot after its ticks ([`Self::snapshot`]) and the snapshot is packed on
    /// its own thread while the next tick steps ([`Self::step_beside`]). The picture then
    /// trails the simulation by one tick, and the frame clock runs from the tick it shows
    /// ([`Self::staged_tick`]). `pore_sweep`: [`crate::voxel::PackConfig::pore_sweep`].
    pub fn pack_beside(&mut self, pore_sweep: u32) {
        self.behind = Some(Box::new(Behind {
            copier: snapshot::SnapshotCopier::new(pore_sweep),
            snap: PackSnapshot::default(),
            pending: false,
        }));
    }

    /// Whether [`Self::pack_beside`] is on.
    pub fn packs_beside(&self) -> bool {
        self.behind.is_some()
    }

    /// Copy what the pack reads of the world now (a tick not packed yet is replaced, its
    /// pore windows kept). Returns the copy's milliseconds, or `None` when
    /// [`Self::pack_beside`] is off.
    pub fn snapshot(&mut self, world: &World, flora: &Flora, fauna: &Fauna) -> Option<f64> {
        let b = self.behind.as_mut()?;
        b.copier.fill(&world.view(), flora.view(), fauna.view(), &mut b.snap);
        b.pending = true;
        Some(b.snap.copy_ms())
    }

    /// Whether a snapshot waits to be packed.
    pub fn snapshot_pending(&self) -> bool {
        self.behind.as_ref().is_some_and(|b| b.pending)
    }

    /// Run `step` (the next tick) on this thread while the waiting snapshot, if any, is packed
    /// on another. A refused pack leaves the snapshot waiting.
    pub fn step_beside<R>(&mut self, step: impl FnOnce() -> R) -> R {
        let Some(mut b) = self.behind.take().filter(|b| b.pending) else { return step() };
        let (staged, r) = self.stage_snapshot_beside(&mut b.snap, step);
        b.pending = !staged;
        self.behind = Some(b);
        r
    }

    /// Pack the waiting snapshot here and now (no tick is coming to pack it beside: the run
    /// is paused). False when it was refused, or none waits.
    pub fn stage_snapshot_now(&mut self) -> bool {
        let Some(mut b) = self.behind.take() else { return false };
        let staged = b.pending && self.stage_snapshot(&mut b.snap);
        if staged {
            b.pending = false;
        }
        self.behind = Some(b);
        staged
    }

    /// The tick of the world last staged, if any: what the frame clock should run from
    /// when the pack trails the simulation ([`VoxelGpuSink::stage_snapshot_beside`]).
    pub fn staged_tick(&self) -> Option<u64> {
        self.staged_tick
    }

    /// Milliseconds the last pack took (refused or not), and its phases on the thread it
    /// ran on (`pack-profile`; a pack run beside the step, [`Self::stage_snapshot_beside`]).
    pub fn last_pack(&self) -> (f64, &[(&'static str, f64)]) {
        (self.last_pack_ms, &self.last_phases)
    }

    /// What the last pack did with the terrain (DIG-PATH): patched where the change record
    /// said it moved, or packed in full.
    pub fn last_terrain_pack(&self) -> TerrainPack {
        self.packer.last_terrain
    }

    /// DIG-PATH's switch: `false` packs every terrain edit in full, as before DIG-PATH (for
    /// measuring the two paths side by side). On by default.
    pub fn set_terrain_patch(&mut self, on: bool) {
        self.packer.terrain_patch = on;
    }

    /// DIG-512's switch: `false` starts the stands' change-only rebuild again from nothing
    /// on every patched terrain edit (DIG-PATH's path), instead of restamping only the
    /// stands the edit can reach. On by default.
    pub fn set_stand_patch(&mut self, on: bool) {
        self.packer.stand_patch = on;
    }

    /// The frame's time: the sim's `tick` plus the `fraction` of the next tick elapsed.
    /// The lit tier's water animates on it (`[light] water_hz` steps a second of sim
    /// time), and redraws a frame whose step has moved while there is water; the flat
    /// tier ignores it.
    ///
    /// The weather eases on it (`cubarium_gpu::weather`); a preview
    /// ([`Self::set_weather_preview`]) sets the weather here, every frame, from its script.
    pub fn set_clock(&mut self, tick: u64, fraction: f64) {
        self.set_clocks(tick, fraction, tick as f64 + fraction.clamp(0.0, 1.0));
    }

    fn set_clocks(&mut self, tick: u64, fraction: f64, pose_tick: f64) -> u64 {
        let clocks_at = Instant::now();
        self.clock_s = (tick as f64 + fraction) / f64::from(cubarium_voxel::TICK_HZ);
        if let Some((preview, start)) = &mut self.weather_preview {
            let hz = f64::from(cubarium_voxel::TICK_HZ);
            let now = (tick as f64 + fraction) / hz;
            let (t0, tick0) = *start.get_or_insert((now, tick));
            let view = preview.at(now - t0, tick0, hz);
            let (tops, width) = (&self.tops.1, self.renderer.params().width);
            self.renderer.set_weather(super::weather::weather_of(&view, |x, z| {
                super::weather::top_of(tops, width, x, z)
            }));
        }
        self.renderer.set_clock(FrameClock::at(
            tick,
            fraction,
            f64::from(self.water_hz),
            f64::from(cubarium_voxel::TICK_HZ),
            self.water_smooth,
        ));
        self.ease_sky();
        // The glowcaps' candles move on the frame clock; the light they cast follows at the
        // tick (`Packer::prepare`).
        if let Some(c) = self.packer.candle {
            self.renderer.set_emit_gains(&candle_gains(Some(c), self.clock_s));
        }
        // GLOW-EASE: every emitter's colour on the frame clock (its ramp, flicker, candle),
        // and every vine cell's old tile while it cross-fades (round 2, both tiers).
        if self.packer.emit_table_live() || !self.emit_cells.is_empty() {
            let mut cells = std::mem::take(&mut self.emit_cells);
            self.packer.emit_cells(self.clock_s, &mut cells);
            self.renderer.set_emit_cells(&cells);
            self.emit_cells = cells;
        }
        // The world's clock; the presenter times its emitters on the fauna layer's.
        let frame = self.packer.effects.frame_world(self.clock_s);
        self.renderer.set_particles(&frame.packet());
        // RS-DRAW: the rimling's swarms where they are at this frame's clock.
        let mut pods = Vec::new();
        self.packer.effects.pods_world(self.clock_s, &mut pods);
        self.renderer.set_pods(&pods);
        let before_figures = self.renderer.content_version();
        self.move_figures(pose_tick);
        self.figure_laps.clocks_ms = clocks_at.elapsed().as_secs_f64() * 1e3;
        before_figures
    }

    /// The figures at clock `t` (ticks) to the renderer, and to picking. The lit tier moves
    /// them every frame; the flat tier, which redraws at the tick rate, once a tick.
    fn move_figures(&mut self, t: f64) {
        // PIC-COST: only the animals the picture can show are posed (the followed and the
        // highlighted ones wherever they are); without a view (the flat tier), every one.
        let sizes = self.figure_track.as_ref().map_or((0.0, 0.0), |t| (t.config().pose_min_px, t.config().shadow_min_px));
        let keep = self.figure_view.take().map(|(view, follow)| {
            let p = self.renderer.params();
            let margin = crate::voxel::figure::FigureKeep::MARGIN;
            // The copies the life passes draw (their own lap law and margin), each one's ground.
            let dims = (p.width, p.height, p.depth);
            let laps = cubarium_gpu::wgpu_backend::render_core::life::life_laps(&view, dims, p.wrap_z, 48.0);
            let grounds = cubarium_gpu::wgpu_backend::mesh_core::lap_grounds(&view, [p.width as f32, p.height as f32, p.depth as f32], &laps, margin as f32);
            crate::voxel::figure::FigureKeep {
                grounds,
                height: f64::from(p.height),
                toward: self.renderer.sun_direction().map(f64::from),
                margin,
                always: follow.into_iter().chain(self.figure_highlight.map(|h| h.0)).collect(),
                sight: Some(figure_sight(&view, sizes)),
            }
        });
        let Some(track) = &mut self.figure_track else { return };
        let p = self.renderer.params();
        if !p.lit {
            let tick = t.floor() as u64;
            if self.figure_tick == Some(tick) {
                return;
            }
            self.figure_tick = Some(tick);
        }
        let models = self.feed_figures.as_ref().map_or(&self.packer.figure_models, |(m, _)| m.as_ref());
        let grounds = keep.as_ref().map_or(0, |k| k.grounds.len());
        // PIC-COST: `CUBARIUM_FIGURE_KEEP_LOG=N` prints the posed and unposed figures every N
        // moves (a development log; nothing drawn). POSE-FAR: with `CUBARIUM_FIGURE_SIZE_LOG=1`
        // too, the posed bodies' sizes in the picture by species. `CUBARIUM_FIGURE_KEEP_STILL=1`
        // applies the keep on a paused world (captures).
        static KEEP_LOG: std::sync::OnceLock<(u64, bool, bool)> = std::sync::OnceLock::new();
        let (every, size_log, still) = *KEEP_LOG.get_or_init(|| {
            let on = |k: &str| std::env::var(k).is_ok_and(|v| v == "1");
            (std::env::var("CUBARIUM_FIGURE_KEEP_LOG").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
                on("CUBARIUM_FIGURE_SIZE_LOG"), on("CUBARIUM_FIGURE_KEEP_STILL"))
        });
        let logged = every > 0 && {
            static MOVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            MOVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % every == 0
        };
        let keep_seen = keep.clone().filter(|_| logged && size_log);
        track.keep_when_still(still);
        track.keep(keep);
        // POSE-PAR: the walk split over the presenter's helpers. The calling thread waits in
        // the pool, so `pose_threads` threads pose in all.
        let threads = track.config().pose_threads.max(1);
        if threads > 1 && self.pose_pool.is_none() {
            self.pose_pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .thread_name(|i| format!("cubarium-pose-{i}"))
                .build()
                .map_err(|e| eprintln!("cubarium: the figure walk's helpers: {e}; posing on one thread"))
                .ok()
                .map(std::sync::Arc::new);
        }
        // FINE-MOVE: the same helpers walk the fine pass's cover bricks (the core may be new).
        if let Some((core, _)) = &mut self.core {
            core.set_helpers(self.pose_pool.clone());
        }
        let walk_at = Instant::now();
        let (frame, figures) = track.frame_on(t, self.figure_highlight, models, self.pose_pool.as_deref(), threads);
        let seen_at = Instant::now();
        self.figure_laps.walk_ms = (seen_at - walk_at).as_secs_f64() * 1e3;
        if logged {
            eprintln!("figure_keep posed={} unposed={} grounds={grounds}", frame.figures.len(), track.unposed().len());
            if let Some(k) = keep_seen {
                let names: rustc_hash::FxHashMap<u64, String> =
                    self.packer.fine_animals.iter().map(|a| (a.id, format!("{:?}", a.founder))).collect();
                eprintln!("{}", figure_size_table(&k, &figures, &names, p.width, if p.wrap_z { p.depth } else { 0 }));
            }
        }
        // Frame-tagged picks retain the same model cells the frame drew.
        let voxels = models.voxels();
        self.fine_seen.clear();
        self.fine_heights.clear();
        // The first frame after opening a world or changing rigs moves figures
        // before prepare_fine installs the drivers. Keep every candidate's pose
        // input for that frame. Each driver still selects only its own bodies.
        let loading = self.fine_models.is_none() && self.fine_unavailable.is_none();
        if self.fine_config.enabled && (loading || !self.fine_rigged.is_empty()) && !self.packer.fine_animals.is_empty() {
            let rigged: rustc_hash::FxHashMap<u64, cubarium_voxel_fauna::Founder> = self.packer.fine_animals.iter()
                .filter(|a| loading || self.fine_rigged.iter().any(|r| r.founder == a.founder))
                .map(|a| (a.id, a.founder))
                .collect();
            self.fine_seen.extend(frame.figures.iter().filter_map(|f| Some((f.id, *rigged.get(&f.id)?, [f.a.pos[0], f.a.pos[2]]))));
            // PIC-COST: the fine poses walk on out of view (a body coming back mid-stride
            // is mid-stride): the unposed figures' places too.
            self.fine_seen.extend(track.unposed().iter().filter_map(|&(id, pos)| Some((id, *rigged.get(&id)?, [pos[0], pos[2]]))));
            // SKEWGAZE-GLIDE: their heights alongside.
            self.fine_heights.extend(frame.figures.iter().filter(|f| rigged.contains_key(&f.id)).map(|f| (f.id, f.a.pos[1])));
            self.fine_heights.extend(track.unposed().iter().filter(|(id, _)| rigged.contains_key(id)).map(|&(id, pos)| (id, pos[1])));
        }
        let set_at = Instant::now();
        self.figure_laps.seen_ms = (set_at - seen_at).as_secs_f64() * 1e3;
        self.renderer.set_figures(frame);
        self.renderer.set_unposed_figures(track.unposed());
        let pick_at = Instant::now();
        self.figure_laps.set_ms = (pick_at - set_at).as_secs_f64() * 1e3;
        self.figure_pick = Arc::new(FigurePick {
            s: p.s,
            rise: p.rise,
            base: p.base + self.renderer.view_y(),
            width: p.width,
            figures,
            voxels,
        });
        self.figure_laps.pick_ms = pick_at.elapsed().as_secs_f64() * 1e3;
    }

    /// PIC-COST: the free camera's `view` of the next picture (bent as the core draws it) and
    /// the animal it follows: the next clock's figure move poses only the animals that view
    /// can show or shade into, and the followed and highlighted ones. `None`: every animal.
    pub fn set_figure_view(&mut self, view: Option<(cubarium_gpu::wgpu_backend::render_core::CoreView, Option<u64>)>) {
        self.figure_view = view;
    }

    /// Whether animals are drawn as models (`[figures] animals = "models"`).
    pub fn figures_on(&self) -> bool {
        self.figure_track.is_some()
    }

    /// Draw animal `id` with `cells` (a model's cells, facing +x from its anchor) in place
    /// of its baked model from the next staged tick on, or with its own again (`None`): a
    /// capture's hook (the FEED-RIG flipbook arm, `examples/voxel_feed_capture.rs`). A
    /// changed model cross-fades over `[figures] swap_s` as any swap does.
    pub fn set_figure_cells(&mut self, id: u64, cells: Option<Arc<Vec<crate::voxel::model::ModelCell>>>) {
        match cells {
            Some(c) => self.packer.figure_cells.insert(id, c),
            None => self.packer.figure_cells.remove(&id),
        };
    }

    /// Draw animal `id` leaning `mix` toward white (the model pass's highlight), from the
    /// next clock on.
    pub fn set_figure_highlight(&mut self, highlight: Option<(u64, f32)>) {
        if highlight != self.figure_highlight {
            self.figure_highlight = highlight;
            self.figure_tick = None;
        }
    }

    /// Draw animals with the live settings `m` (movement, subpixel placement: the app's
    /// Settings page) from the next clock on. Nothing with stamped animals.
    pub fn set_figure_motion(&mut self, m: FigureMotion) {
        if let Some(track) = &mut self.figure_track
            && track.set_motion(m)
        {
            // The flat tier moves its figures once a tick: this tick's move again.
            self.figure_tick = None;
        }
    }

    /// The particle feed's knobs while it runs (the Settings tab's level), from the last
    /// frame's clock on: kinds turned off fade out, kinds turned on ease in
    /// ([`crate::voxel::effects::Effects::set_config`]).
    pub fn set_particles(&mut self, config: crate::voxel::effects::ParticleConfig) {
        let now = self.clock_s;
        // The renderer draws a kind from the moment it is turned on (the feed eases it in); one
        // turned off stays drawn while the feed fades its emitters out, so it never pops.
        let was = self.renderer.particle_book().look();
        let mut look = config.look();
        look.on |= was.on;
        for (k, w) in look.kinds.iter_mut().zip(was.kinds) {
            *k |= w;
        }
        self.renderer.set_particle_look(look);
        self.renderer.set_pod_look(config.rimling.look());
        self.packer.effects.set_config(config, now);
    }

    /// The live settings the animals are drawn with; `None` with stamped animals.
    pub fn figure_motion(&self) -> Option<FigureMotion> {
        self.figure_track.as_ref().map(FigureTrack::motion)
    }

    /// The last frame's figures, for picking.
    pub fn figure_pick(&self) -> Arc<FigurePick> {
        self.figure_pick.clone()
    }

    /// Latest model tile packing, for explicit diagnostics and captures.
    pub fn figure_atlas_stats(&self) -> cubarium_gpu::figures::FigureAtlasStats {
        self.renderer.figure_atlas_stats()
    }

    /// The model pass's mean GPU milliseconds over the frames that drew it, and how many.
    pub fn figure_gpu(&self) -> (f64, u64) {
        (self.figure_ms / self.figure_frames.max(1) as f64, self.figure_frames)
    }

    /// GPU milliseconds a drawn frame spends in the walk and in the plant pass (its layer
    /// and its shade; 0 with stamped plants), summed so far, and the frames summed.
    pub fn walk_plant_gpu(&self) -> (f64, f64, u64) {
        self.walk_plant_ms
    }

    /// The plant pass's latest cell list, when plants are models.
    pub fn plant_stats(&self) -> Option<cubarium_gpu::plants::PlantStats> {
        self.renderer.plant_stats()
    }

    /// The plant pass's drawn cell list and the frame clock it was last drawn at: for
    /// captures that follow single plant cells.
    pub fn plant_drawn(&self) -> Option<(&cubarium_gpu::plants::PlantList, f64)> {
        self.renderer.plant_drawn()
    }

    /// DEV-ROWS: a torus's distance haze and horizon from `light` (`[light] torus_haze_*`,
    /// `horizon*`), in the renderer's numbers and the render core's haze, from the next
    /// picture.
    pub fn set_torus_view(&mut self, light: &crate::voxel::LightConfig, voxel_m: f64) -> Result<()> {
        let mut params = self.renderer.params();
        params.torus_haze_enabled = light.torus_haze_enabled;
        params.torus_haze_start_worlds = light.torus_haze_start_worlds;
        params.torus_haze_ramp_worlds = light.torus_haze_ramp_worlds;
        params.torus_haze_curve = light.torus_haze_curve;
        params.horizon = horizon_of(light, voxel_m);
        self.renderer.set_params(params)?;
        if let Some((core, _)) = &mut self.core {
            core.set_torus_haze(light.torus_haze_enabled, light.torus_haze_start_worlds,
                light.torus_haze_ramp_worlds, light.torus_haze_curve);
        }
        Ok(())
    }

    /// Capture-only: draw the lit tier's derived water flow field over the water instead
    /// of the water (`VoxelParams::debug_flow`). Never set by the live display.
    pub fn set_debug_flow(&mut self, on: bool) -> Result<()> {
        let mut params = self.renderer.params();
        params.debug_flow = on;
        self.renderer.set_params(params)
    }

    /// Capture-only (NIGHT-LIGHT): draw the nights with this sky light instead of the
    /// config's `[light] night_*`. Never set by the live display.
    pub fn set_night_light(&mut self, night: cubarium_gpu::weather::NightLight) -> Result<()> {
        let mut params = self.renderer.params();
        params.night = night;
        self.renderer.set_params(params)
    }

    /// Capture-only (REAL-LIGHT round 2): draw with these real-light knobs instead of the
    /// config's (the winter lever off beside on).
    pub fn set_real_light(&mut self, real: cubarium_gpu::weather::RealLight) -> Result<()> {
        let mut params = self.renderer.params();
        params.real = real;
        self.renderer.set_params(params)
    }

    /// Capture-only: draw every world staged from now on as if it were raining (the rain
    /// streaks, and the lit tier's rain rings), whatever its weather. Never set by the
    /// live display.
    pub fn set_force_rain(&mut self, on: bool) {
        self.force_rain = on;
    }

    /// Capture-only (`--weather-preview`): draw the weather from a scripted loop starting
    /// at the next frame, whatever the world's own weather is. `None` goes back to the
    /// world's. Never set by the live display.
    pub fn set_weather_preview(&mut self, preview: Option<super::weather::WeatherPreview>) {
        self.weather_preview = preview.map(|p| (p, None));
    }

    /// Move the first sky plane's ease (on the presenter's clock, which runs while the sim
    /// stands still): smoothstep from open sky to the plane over `sky_fade_s`.
    fn ease_sky(&mut self) {
        let Some(start) = self.sky_fade else { return };
        let now = self.presenter_now.unwrap_or_else(Instant::now);
        let t = (now.saturating_duration_since(start).as_secs_f32() / self.sky_fade_s.max(1e-3)).clamp(0.0, 1.0);
        self.renderer.set_sky_lift(1.0 - t * t * (3.0 - 2.0 * t));
        if t >= 1.0 {
            self.sky_fade = None;
        }
    }

    /// Whether the first sky plane is still easing in ([`OffscreenOptions::sky_fade_s`]).
    pub fn light_fading(&self) -> bool {
        self.sky_fade.is_some()
    }

    /// A still world's poll, without packing: whether the sky plane for the terrain last
    /// staged has been baked and waits for one pack to take it in.
    pub fn sky_landed(&mut self) -> bool {
        match self.packer.light.as_mut() {
            Some(l) if !l.current => l.worker.wait(Duration::ZERO),
            _ => false,
        }
    }

    /// A still world's poll, without packing: take in the light shafts' first bake once it
    /// has finished (a pack or a redrawn frame would; a still world has neither).
    pub fn land_shafts(&mut self) {
        let sun = self.renderer.params().sun;
        if let Some(sv) = &mut self.sunvis {
            sv.frame(self.clock_s, sun, &mut self.renderer);
        }
    }

    /// Whether the lit tier's sky plane for the terrain last staged is still being
    /// computed off the loop thread; until it arrives the picture keeps the sky it had.
    /// Always false in the flat tier. A capture that must show the finished light stages
    /// again until this is false.
    pub fn light_pending(&self) -> bool {
        let packer = match &self.split {
            Some(s) => s.light_pending,
            None => self.packer.light_pending(),
        };
        packer || self.sunvis.as_ref().is_some_and(|s| s.pending())
    }

    /// Wait up to `timeout` for the lit tier's sky plane being computed off this thread,
    /// without packing: true once it has finished (the next [`Self::stage_world`] takes it
    /// in), false if it has not by then. True at once when no sky plane is awaited (the flat
    /// tier, or it is in), so a caller staging until [`Self::light_pending`] clears stages
    /// again, as it would have. A still world waits here instead of packing to poll.
    pub fn wait_sky(&mut self, timeout: Duration) -> bool {
        match self.packer.light.as_mut() {
            Some(l) if !l.current => l.worker.wait(timeout),
            _ => true,
        }
    }

    /// Capture-only: point the lit tier's sun somewhere else (normalised; at or below the
    /// horizon, no sun), as a moving sun would. The light shafts' volume follows it by
    /// rebaking (`[light] volumetric_rebake_s`).
    pub fn set_sun(&mut self, sun: [f32; 3]) -> Result<()> {
        let mut params = self.renderer.params();
        params.sun = sun_direction(sun);
        self.renderer.set_params(params)
    }

    /// The light shafts' bakes so far: how many, their mean wall time in milliseconds, how
    /// many were skipped as unchanged, and the threads a bake runs on.
    pub fn sunvis_bakes(&self) -> Option<(u64, f64, u64, usize)> {
        self.sunvis.as_ref().map(|s| {
            (s.baked, s.bake_ms / s.baked.max(1) as f64, s.unchanged, s.threads)
        })
    }

    /// Pack the next staged world in full, as a first tick does. For
    /// `examples/pack_profile.rs`'s check of the change-only uploads.
    #[doc(hidden)]
    pub fn pack_next_in_full(&mut self) {
        self.packer.delta.full = true;
    }

    /// What the last staged pack will upload, KiB: its voxel bricks (or volume) and the
    /// slow planes the images lack. For `examples/pack_profile.rs`.
    pub fn last_upload_kib(&self) -> f64 {
        self.renderer.last_upload_bytes() as f64 / 1024.0
    }

    /// Style slots the last pack used, of `MAX_STYLES`, and how many follow a candle curve.
    /// For captures.
    pub fn styles_used(&self) -> (usize, usize) {
        let p = &self.packer.palette;
        let keys = (0..MAX_STYLES).filter_map(|s| p.key(s as u8));
        (p.live(), keys.filter(|k| palette::curve_of(k) != 0).count())
    }

    /// The lit tier's emitting voxels in the last pack, with their emissive colours in
    /// linear light: empty in the flat tier and with emission off. For captures.
    pub fn emitters(&self) -> &[((u32, u32, u32), [f32; 3])] {
        self.packer.light.as_ref().map_or(&[], |l| &l.emitters)
    }

    /// GLOW-EASE round 2: the cells whose colour or vine tile swap began in the last pack
    /// (a flush vine's at its rock face), whether or not they fade. For captures.
    pub fn colour_switches(&self) -> Vec<(u32, u32, u32)> {
        let p = self.renderer.params();
        self.packer.switched.iter().map(|&c| cell_xyz(c, p.width, p.height)).collect()
    }

    /// GLOW-EASE's targets in the last pack: each emitting cell and what it should glow
    /// (its colour times its level), before the ramps, the flicker and the candle. Empty
    /// in the flat tier and with emission off. For captures.
    pub fn emit_targets(&self) -> Vec<((u32, u32, u32), [f32; 3])> {
        let p = self.renderer.params();
        self.packer
            .ease_targets
            .iter()
            .map(|t| (cell_xyz(t.cell, p.width, p.height), t.rgb.map(|k| k * t.level)))
            .collect()
    }

    /// Draw these covered faces instead of the flora's own (`None` goes back to the
    /// flora's): a fixture that poses spur phases and dormancy the simulation would take
    /// hours to reach.
    pub fn set_cover_draws(&mut self, draws: Option<Vec<FaceDraw>>) {
        self.packer.stands.set_cover_draws(draws.clone());
        self.packer.cover_override = draws;
    }


    /// What this sink has spent, cumulatively: packing ticks, and drawing frames. The
    /// run loop prints the difference between two of these.
    pub fn draw_split(&self) -> (f64, f64) {
        (self.pack_ms, self.present_ms)
    }

    /// Frames drawn, and the GPU's milliseconds over them, cumulatively: uploads, the
    /// slab walk, the present pass. A tool prints the difference between two of these.
    pub fn gpu_stage_totals(&self) -> (u64, [f64; 3]) {
        (self.frames, self.gpu_stages)
    }



    /// Dim the sky to the founding pulse at `seconds`.
    fn pulse(&mut self, seconds: f64) -> Result<()> {
        let mut params = self.renderer.params();
        let base = *self
            .founding_sky
            .get_or_insert((params.sky, params.sky_horizon));
        let k = crate::voxel::present::founding_pulse(seconds);
        let dim = |c: [f32; 3]| [c[0] * k, c[1] * k, c[2] * k];
        params.sky = dim(base.0);
        params.sky_horizon = dim(base.1);
        self.renderer.set_params(params)
    }

    /// The world exists: put the sky back where the palette had it. In the lit tier that
    /// waits for the world's sky plane (the first pack that has it), so the first world
    /// frame is drawn in its finished light and the founding pulse covers the wait.
    pub fn founded(&mut self) -> Result<()> {
        if self.founding_sky.is_some() && self.renderer.params().lit {
            self.awaiting_light = true;
            return Ok(());
        }
        self.restore_sky()
    }

    fn restore_sky(&mut self) -> Result<()> {
        restore_sky(&mut self.founding_sky, &mut self.renderer)
    }


    /// Hand the viewer this frame if enough time has passed since the last one.
    fn feed_web(&mut self) -> Result<()> {
        let Some((_, period)) = &self.web else {
            return Ok(());
        };
        let period = *period;
        let now = Instant::now();
        if self
            .web_last
            .is_some_and(|t| (now - t).as_secs_f64() < period)
        {
            return Ok(());
        }
        self.web_last = Some(now);
        let p = self.renderer.params();
        let rgba = self.renderer.read_raster(&self.gpu)?;
        let raster = self
            .web_raster
            .get_or_insert_with(|| cube_proto::Raster::black(p.raster_w as u16, p.raster_h as u16));
        for (rgb, px) in raster
            .as_bytes_mut()
            .chunks_exact_mut(3)
            .zip(rgba.chunks_exact(4))
        {
            rgb.copy_from_slice(&px[..3]);
        }
        if let Some((web, _)) = self.web.as_mut() {
            web.submit(Output::Ring(raster))?;
        }
        self.web_frames += 1;
        self.web_ms += (Instant::now() - now).as_secs_f64() * 1e3;
        Ok(())
    }



}

impl VoxelGpuSink<GpuTarget> {
    /// Open the device and build the renderer for this world and projection.
    pub fn new(cfg: &VoxelConfig, proj: Projection, options: VoxelGpuSinkOptions) -> Result<VoxelGpuSink> {
        let kind = options.target;
        // The panel presents on its own thread. Development-window rendering stays
        // inside the host event loop's redraw callback on every platform.
        let (gpu, window) = GpuTarget::prepare(
            kind, "cubarium — voxel strip (GPU)", (u32::from(proj.raster_w), u32::from(proj.raster_h)), cubarium_gpu::wgpu_backend::WORLD_SAMPLED_TEXTURES,
        )?;
        Self::build(cfg, proj, options, Some(gpu), false, |gpu, renderer| {
            GpuTarget::open(kind, gpu, renderer, "cubarium — voxel strip (GPU)", true, window)
        })
    }

    /// A headless sink on a device the caller opened: RTX-TRIAL's own
    /// (`Gpu::open_ray_query_trial`; the app's own device asks for ray queries where allowed, RTX-APP).
    pub fn headless_on(cfg: &VoxelConfig, proj: Projection, options: VoxelGpuSinkOptions, gpu: Arc<Gpu>) -> Result<VoxelGpuSink> {
        let kind = super::GpuTargetKind::Headless;
        let options = VoxelGpuSinkOptions { target: kind, ..options };
        Self::build(cfg, proj, options, Some(gpu), false, |gpu, renderer| {
            GpuTarget::open(kind, gpu, renderer, "cubarium — voxel strip (GPU)", true, None)
        })
    }

    /// A measurement/capture target at an exact output size, pixels. Set before the
    /// first frame; its normal presentation pass is included in the render wall time.
    pub fn set_headless_size(&mut self, size: (u32, u32)) -> Result<()> {
        anyhow::ensure!(self.frames == 0 && matches!(self.target, GpuTarget::Headless(_)),
            "set_headless_size needs a headless sink before its first frame");
        let sized = cubarium_gpu::target::Headless::with_size(&self.gpu, &self.renderer, size)?;
        self.target.destroy(&self.gpu, &mut self.renderer);
        self.target = GpuTarget::Headless(Box::new(sized));
        Ok(())
    }

    /// The sized headless attachment, including its letterbox, as sRGB RGBA8.
    pub fn read_headless_output(&self) -> Result<Vec<u8>> {
        match &self.target {
            GpuTarget::Headless(target) => target.read_output(&self.gpu, &self.renderer),
            _ => anyhow::bail!("read_headless_output needs a headless sink"),
        }
    }

    /// What the panel has actually been shown, where the target knows: presented frames
    /// and frames the loop had nowhere to put. `None` when every frame drawn is
    /// presented, which is every target but the panel's presenting thread.
    pub fn presented(&self) -> Option<(u64, u64)> {
        self.target.presented()
    }

    /// Where a present's time went over the last `seconds`, and what never became one.
    ///
    /// **This is the line that says what the panel's ceiling is.** Each phase is per
    /// present, so they sum to the interval the thread had per frame: mostly idle means
    /// this thread is not the ceiling; mostly fence means the GPU; mostly submit means a
    /// driver that renders on the calling thread; mostly slots means the daemon's pacing.
    /// The redraw-versus-re-present split says whether it is the world pass or the
    /// upscale onto the panel.
    pub fn presenter_line(&mut self, seconds: f64) -> Option<String> {
        let mut now = self.target.sample()?;
        now.refused_packs = self.packs_skipped;
        let since = now.since(&self.presenter_mark);
        self.presenter_mark = now;
        Some(since.line(seconds, &self.gpu.name))
    }

    /// Draw the founding frame: whatever is staged — an empty world, before the real one
    /// exists — under a sky at [`crate::voxel::present::founding_pulse`]'s brightness.
    ///
    /// The uniform block is the only thing that moves, so this costs one buffer write and
    /// the same draw every other frame pays.
    pub fn founding(&mut self, seconds: f64) -> Result<()> {
        self.founding_since
            .get_or_insert_with(|| Instant::now() - Duration::from_secs_f64(seconds.max(0.0)));
        self.pulse(seconds)?;
        self.render()
    }

    /// Draw one frame of whatever was last staged, and present it.
    pub fn render(&mut self) -> Result<()> {
        if self.awaiting_light
            && let Some(since) = self.founding_since
        {
            self.pulse(since.elapsed().as_secs_f64())?;
        }
        if let Some(sv) = &mut self.sunvis {
            sv.frame(self.clock_s, self.renderer.params().sun, &mut self.renderer);
        }
        let started = Instant::now();
        let ms = self.target.draw(&self.gpu, &mut self.renderer, ())?;
        // APP-CACHE: what this frame compiled reaches the disk even if the process is killed.
        warm::save_soon(&self.gpu, "a frame");
        self.frames += 1;
        if !self.renderer.redrew_last() {
            self.reshown += 1;
        }
        self.gpu_ms += ms;
        if let Some(split) = self.renderer.gpu_split(&self.gpu) {
            for (acc, stage) in self.gpu_stages.iter_mut().zip(split) {
                *acc += stage;
            }
        }
        if self.figure_track.is_some()
            && self.renderer.redrew_last()
            && let Some(ms) = self.renderer.figure_gpu_ms(&self.gpu)
        {
            self.figure_ms += ms;
            self.figure_frames += 1;
        }
        if self.renderer.redrew_last()
            && let Some((walk, plants)) = self.renderer.walk_plant_gpu_ms(&self.gpu)
        {
            self.walk_plant_ms.0 += walk;
            self.walk_plant_ms.1 += plants;
            self.walk_plant_ms.2 += 1;
        }
        self.present_ms += (Instant::now() - started).as_secs_f64() * 1e3;
        if let Some(dir) = &self.capture {
            let at = Instant::now();
            let p = self.renderer.params();
            let rgba = self.renderer.read_raster(&self.gpu)?;
            let path = dir.join(format!("voxel-gpu-{:06}.png", self.frames));
            cubarium_gpu::target::write_png(&path, p.raster_w, p.raster_h, &rgba)?;
            self.capture_ms += (Instant::now() - at).as_secs_f64() * 1e3;
        }
        self.feed_web()?;
        Ok(())
    }

    /// True once the target wants the run to stop (the development window was closed).
    pub fn should_quit(&mut self) -> bool {
        self.target.should_quit()
    }

    /// Whether Ctrl+S was pressed in the development window since the last call.
    pub fn take_save_request(&mut self) -> bool {
        self.target.take_save_request()
    }

    /// Report what the frames cost and stop.
    pub fn finish(&mut self) -> Result<()> {
        let n = self.frames.max(1) as f64;
        let t = self.ticks_staged.max(1) as f64;
        let p = self.renderer.params();
        eprintln!(
            "cubarium voxel --sink gpu: {} frames at {}x{} ({} px/voxel, depth step {}); \
             GPU {:.3} ms/frame (upload {:.3}, slab walk {:.3}, present {:.3}); \
             target draw {:.3} ms/frame; pack {:.3} ms/pack over {} packs, \
             {:.0} KiB per pack; {} frames re-presented an unchanged raster; \
             roof from {}",
            self.frames,
            p.raster_w,
            p.raster_h,
            p.s,
            p.rise,
            self.gpu_ms / n,
            self.gpu_stages[0] / n,
            self.gpu_stages[1] / n,
            self.gpu_stages[2] / n,
            self.present_ms / n,
            self.pack_ms / t,
            self.ticks_staged,
            self.renderer.upload_totals().0 as f64 / 1024.0 / t,
            self.reshown,
            if p.roof_from_texture {
                "the uploaded table"
            } else {
                "a column walk in the shader"
            },
        );
        if self.walk_plant_ms.2 > 0 {
            let (walk, plants, frames) = self.walk_plant_ms;
            eprintln!(
                "cubarium voxel --sink gpu: walk {:.3} + plant pass {:.3} GPU ms/frame over {frames} redrawn frames",
                walk / frames as f64,
                plants / frames as f64,
            );
        }
        if self.figure_track.is_some() {
            let (ms, n) = self.figure_gpu();
            eprintln!(
                "cubarium voxel --sink gpu: model pass {ms:.3} GPU ms/frame over {n} frames; \
                 {} tiles had no room in the atlas",
                self.renderer.figures_dropped()
            );
        }
        if self.capture.is_some() {
            eprintln!(
                "cubarium voxel --sink gpu: captures cost {:.2} ms/frame (readback + PNG)",
                self.capture_ms / n
            );
        }
        if self.target.sample().is_some() {
            let run = self.opened.elapsed().as_secs_f64();
            let mut all = self.target.sample().expect("the target has a presenter");
            all.refused_packs = self.packs_skipped;
            eprintln!(
                "cubarium voxel --sink gpu: over {:.0} s the loop drew {} frames; {}",
                run,
                self.frames,
                all.line(run, &self.gpu.name),
            );
        }
        if let Some((n, ms, same, threads)) = self.sunvis_bakes() {
            eprintln!(
                "cubarium voxel --sink gpu: sun-visibility volume baked {n} times, \
                 {ms:.1} ms each on {threads} threads ({same} rebakes skipped as unchanged)"
            );
        }
        if self.packer.style_overflow > 0 {
            eprintln!(
                "cubarium voxel --sink gpu: {} plant voxels fell back to style 0 \
                 (more than {MAX_STYLES} distinct plant styles in one frame)",
                self.packer.style_overflow
            );
        }
        if let Some((web, _)) = self.web.as_mut() {
            eprintln!(
                "cubarium voxel --sink gpu: fed the viewer {} frames, {:.2} ms each",
                self.web_frames,
                self.web_ms / self.web_frames.max(1) as f64
            );
            web.finish()?;
        }
        self.target.finish(&self.gpu, &mut self.renderer)
    }
}

impl<T: SinkTarget> Drop for VoxelGpuSink<T> {
    fn drop(&mut self) {
        self.target.destroy(&self.gpu, &mut self.renderer);
        self.renderer.destroy(&self.gpu);
        // A frame's save still running (`warm::save_soon`) ends first, so none outlives a
        // process that exits after dropping its sink.
        cubarium_gpu::pipeline_cache::join_saves();
        // DRIVER-MEM: the shared device of headless and hosted sinks (`warm::shared_gpu`) can
        // outlive this sink, so `Gpu`'s own save at drop need not run here. The pipelines this
        // sink compiled reach the next process (and spare it the cold compile's minute and its
        // driver memory) only through this save, which writes only when the cache grew.
        warm::save_here(&self.gpu, "the renderer's drop");
    }
}

/// Take `snap` into `mirror` and pack it.
/// COVER-WIRE: the cover bricks' faces put in place on one frame, about (a plant step's
/// changed bricks then go up over a few frames instead of in one stall).
const COVER_PUT_BYTES: usize = 2 << 20;

/// FINE-SPIKE: the parts of one `prepare_fine`, ms on the presenter (the meter's
/// `fine_laps`): the cover build taken in (`took`), the models' loads, the ground paint, the
/// model lists set whole, the bricks put (count and bytes), LIVE's arm, the animals' poses, the
/// instances, the cover's instances and the core's setters.
#[derive(Clone, Copy, Debug, Default)]
pub struct FineLaps {
    pub took: bool,
    pub poll_ms: f64,
    pub load_ms: f64,
    pub ground_ms: f64,
    pub lists_ms: f64,
    pub puts_ms: f64,
    pub puts: u32,
    pub put_bytes: usize,
    pub live_ms: f64,
    pub animals_ms: f64,
    pub instances_ms: f64,
    /// FINE-PLANTS: the plants' step, their models' puts and their instances.
    pub plants_ms: f64,
    pub plant_filter_ms: f64,
    pub plant_slots: usize,
    pub plant_budget_ms: f64,
    pub plant_admitted: usize,
    pub plant_step_ms: f64,
    /// Part of plant_step_ms spent applying a publication, including any
    /// matching not already done during the feed.
    pub plant_observe_ms: f64,
    pub plant_puts_ms: f64,
    pub plant_puts: usize,
    pub plant_put_bytes: usize,
    pub plant_instances_ms: f64,
    pub plant_instances: usize,
    pub cover_instances_ms: f64,
    pub set_ms: f64,
}

fn stage_snapshot_with(stager: Stager<'_>, mirror: &mut Mirror, snap: &mut PackSnapshot) -> bool {
    stager.packer.cover_faces = snap.cover_faces();
    mirror.apply(snap);
    let staged = {
        let (view, flora, fauna) = mirror.views(snap);
        stager.stage(&view, flora, fauna, mirror.hint(snap))
    };
    if staged {
        mirror.packed();
    }
    staged
}

#[path = "plant_near.rs"]
mod plant_near;
pub(crate) use plant_near::plant_near_rule;

#[cfg(test)]
#[path = "plant_scan_indep_tests.rs"]
mod plant_scan_indep_tests;

/// PLANT-CAP: the entries the fine plants a frame draws fine may ask for (NEAREST-COPY: one a
/// stand, its fine copy's): three quarters of what the plant layer's samples can name
/// ([`cubarium_gpu::wgpu_backend::render_core::fine::PLANT_ENTRIES`]), the rest room for level
/// changes (a copy whose level fades takes two) and copies this estimate misses. Past it the
/// fine pass keeps the nearest plants and draws the rest by their coarse cells.
pub(crate) const PLANT_FINE_ENTRIES: u32 = cubarium_gpu::wgpu_backend::render_core::fine::PLANT_ENTRIES / 4 * 3;

/// PLANT-CAP: a stand drawn fine now ranks at this share of its distance for
/// [`keep_nearest`], so a stand at the budget's edge does not go back and forth.
const PLANT_BUDGET_HOLD: f32 = 0.9;

/// PLANT-CAP: each stand's squared distance from the eye of `view` to its nearest copy round
/// the ring (`w` by `d`, wrapping on z where `wrap_z`), at its anchor as [`plant_near_rule`]
/// has it.
pub(crate) fn plant_distance(view: &cubarium_gpu::wgpu_backend::render_core::CoreView, (w, d, wrap_z): (f32, f32, bool)) -> impl Fn(&PlantSlot) -> f32 + '_ {
    let ring = |v: f32, period: f32| v - (v / period).round() * period;
    move |s: &PlantSlot| {
        let dx = ring(s.root[0] as f32 + 0.5 - view.eye[0], w);
        let dy = s.root[1] as f32 - view.eye[1];
        let dz = s.root[2] as f32 + 0.5 - view.eye[2];
        let dz = if wrap_z { ring(dz, d) } else { dz };
        dx * dx + dy * dy + dz * dz
    }
}

const PARALLEL_PLANTS: usize = 4096;

struct PlantRank {
    distance: f32,
    stand: u64,
    held_only: bool,
    row: usize,
}

/// Camera candidates and any tentative row matches for one picture.
/// Retain the exact list so a filter cache miss or replacement can't
/// reinterpret a row index. Dropping a withheld picture drops both.
struct PlantScan {
    list: Arc<Vec<PlantSlot>>,
    ranked: Vec<PlantRank>,
    matched: Option<Box<crate::voxel::fine_plants::PlantMatches>>,
}

impl PlantScan {
    fn new(
        list: Arc<Vec<PlantSlot>>,
        proximity: &(impl Fn(&PlantSlot) -> plant_near::Proximity + Sync),
        dist2: &(impl Fn(&PlantSlot) -> f32 + Sync),
        pool: &rayon::ThreadPool,
    ) -> Self {
        use plant_near::Proximity;
        let ranked = collect_plant_ranks(&list, Some(pool), |(row, s)| {
            s.fine?;
            let held_only = match proximity(s) {
                Proximity::Far => return None,
                Proximity::HeldOnly => true,
                Proximity::Near => false,
            };
            Some(PlantRank { row, stand: s.stand, distance: dist2(s), held_only })
        });
        Self { list, ranked, matched: None }
    }

    fn finish(mut self, list: &Arc<Vec<PlantSlot>>, held: &impl Fn(usize) -> bool, budget: u32) -> Option<(Vec<bool>, usize)> {
        if !Arc::ptr_eq(list, &self.list) { return None; }
        self.ranked.retain_mut(|r| {
            let fine = held(r.row);
            r.distance = plant_rank_distance(r.distance, fine);
            fine || !r.held_only
        });
        Some(plant_flags(self.ranked, budget, list.len()))
    }
}

fn plant_rank_distance(d2: f32, fine: bool) -> f32 {
    if fine { d2 * PLANT_BUDGET_HOLD * PLANT_BUDGET_HOLD } else { d2 }
}

fn rank_plant(
    (row, s): (usize, &PlantSlot),
    near: impl Fn(&PlantSlot, bool) -> bool,
    now: bool,
    dist2: impl Fn(&PlantSlot) -> f32,
) -> Option<PlantRank> {
    s.fine?;
    near(s, now).then(|| PlantRank {
        row, stand: s.stand, distance: plant_rank_distance(dist2(s), now), held_only: false,
    })
}

/// Test the same selection with arbitrary copy counts and stand IDs.
#[cfg(test)]
pub(crate) fn plant_fine_budget(
    list: &[PlantSlot],
    near: &dyn Fn(&PlantSlot, bool) -> bool,
    fine_now: &dyn Fn(u64) -> bool,
    dist2: &dyn Fn(&PlantSlot) -> f32,
    copies: &dyn Fn(&PlantSlot) -> u32,
    budget: u32,
) -> rustc_hash::FxHashSet<u64> {
    let mut ranked: Vec<_> = list.iter().enumerate().filter_map(|row| rank_plant(row, near, fine_now(row.1.stand), dist2)).collect();
    keep_nearest(&mut ranked, budget, |row| copies(&list[row]).max(1));
    ranked.into_iter().map(|r| r.stand).collect()
}

/// Only distance and visibility are parallel. Return one flag per input row so
/// uploads, changes, offscreen births and handovers run in their usual order.
pub(crate) fn plant_selection(
    list: &[PlantSlot],
    near: &(impl Fn(&PlantSlot, bool) -> bool + Sync),
    fine_now: &(impl Fn(usize) -> bool + Sync),
    dist2: &(impl Fn(&PlantSlot) -> f32 + Sync),
    budget: u32,
    pool: Option<&rayon::ThreadPool>,
) -> (Vec<bool>, usize) {
    let ranked = collect_plant_ranks(list, pool, |(row, s)| rank_plant((row, s), near, fine_now(row), dist2));
    plant_flags(ranked, budget, list.len())
}

fn collect_plant_ranks(
    list: &[PlantSlot], pool: Option<&rayon::ThreadPool>,
    rank: impl Fn((usize, &PlantSlot)) -> Option<PlantRank> + Send + Sync,
) -> Vec<PlantRank> {
    if let Some(pool) = pool.filter(|_| list.len() >= PARALLEL_PLANTS) {
        use rayon::prelude::*;
        pool.install(|| list.par_iter().enumerate().with_min_len(1024).filter_map(rank).collect())
    } else {
        list.iter().enumerate().filter_map(rank).collect()
    }
}

fn plant_flags(mut ranked: Vec<PlantRank>, budget: u32, len: usize) -> (Vec<bool>, usize) {
    keep_nearest(&mut ranked, budget, |_| 1);
    let mut selected = vec![false; len];
    for r in &ranked {
        selected[r.row] = true;
    }
    (selected, ranked.len())
}

/// The nearest stands that fit the budget. An existing fine stand ranks at
/// PLANT_BUDGET_HOLD of its distance to keep the edge stable.
fn keep_nearest(ranked: &mut Vec<PlantRank>, budget: u32, copies: impl Fn(usize) -> u32) {
    let order = |a: &PlantRank, b: &PlantRank| a.distance.total_cmp(&b.distance).then(a.stand.cmp(&b.stand));
    // Unequal costs need rank order.
    if ranked.iter().any(|r| copies(r.row) != 1) {
        ranked.sort_unstable_by(order);
        let mut left = budget;
        let n = ranked.iter().take_while(|r| {
            let Some(rem) = left.checked_sub(copies(r.row)) else { return false };
            left = rem;
            true
        }).count();
        ranked.truncate(n);
        return;
    }
    // One entry per stand in the presenter. Partition only on overflow.
    let keep = budget as usize;
    if ranked.len() > keep {
        ranked.select_nth_unstable_by(keep, order);
        ranked.truncate(keep);
    }
}

/// FINE-PLANTS, for captures: a fed world driven on the calling thread
/// ([`VoxelGpuSink::feed_whole`]): its encoder and its terrain's meshes.
pub struct FedCapture {
    pub encoder: encode::Encoder,
    mesh: cubarium_gpu::wgpu_backend::mesh_core::MeshPrep,
    whole_done: Option<u64>,
}

/// Put the sky back where the palette had it, after the founding pulse.
fn restore_sky(founding_sky: &mut Option<([f32; 3], [f32; 3])>, renderer: &mut VoxelRenderer) -> Result<()> {
    if let Some((sky, horizon)) = founding_sky.take() {
        let mut params = renderer.params();
        params.sky = sky;
        params.sky_horizon = horizon;
        renderer.set_params(params)?;
    }
    Ok(())
}

/// What a pack writes of a [`VoxelGpuSink`]: every part but the target, borrowed, so the
/// pack can run on another thread ([`VoxelGpuSink::stage_snapshot_beside`]).
struct Stager<'a> {
    renderer: &'a mut VoxelRenderer,
    packer: &'a mut Packer,
    sunvis: &'a mut Option<SunVisDriver>,
    figure_track: &'a mut Option<FigureTrack>,
    tops: &'a mut (Option<u64>, Vec<u16>),
    founding_sky: &'a mut Option<([f32; 3], [f32; 3])>,
    awaiting_light: &'a mut bool,
    sky_fade: (f32, &'a mut Option<Instant>),
    presenter_now: Option<Instant>,
    /// Whether a frame has been drawn yet: a plane that lands before any is not eased in.
    drawn: bool,
    figure_tick: &'a mut Option<u64>,
    packs_skipped: &'a mut u64,
    ticks_staged: &'a mut u64,
    pack_ms: &'a mut f64,
    last_pack_ms: &'a mut f64,
    staged_tick: &'a mut Option<u64>,
    clock_s: f64,
    weather_preview: bool,
    force_rain: bool,
    /// RENDER-FEED: the GPU world's mark style table, which the style plane holds instead of
    /// the packer's palette (the GPU world composes with the encoder's slots).
    marks: Option<(&'a [VoxelStyle], &'a [u8; cubarium_gpu::voxel::MAX_STYLES], u64)>,
}

#[cfg(test)]
thread_local!(
    /// RF-SWITCH 4c (tests): the CPU packs ([`Stager::stage`]) run on this thread.
    pub(super) static CPU_PACKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }
);

impl Stager<'_> {
    /// [`VoxelGpuSink::stage_world`]'s pack: see there.
    fn stage(self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, hint: Hint<'_>) -> bool {
        let started = Instant::now();
        let done = |pack_ms: &mut f64, last: &mut f64| {
            let ms = (Instant::now() - started).as_secs_f64() * 1e3;
            *pack_ms += ms;
            *last = ms;
        };
        if !self.renderer.can_stage() {
            *self.packs_skipped += 1;
            *self.last_pack_ms = 0.0;
            return false;
        }
        #[cfg(test)]
        CPU_PACKS.with(|c| c.set(c.get() + 1));
        super::pack_timer::start();
        let p = self.renderer.params();
        // The candles' light at the frame clock's time (the tick's, before a clock is set).
        let candle_s = if self.clock_s > 0.0 {
            self.clock_s
        } else {
            view.tick as f64 / f64::from(cubarium_voxel::TICK_HZ)
        };
        let slow = self.packer.prepare_with(view, flora, fauna, candle_s, hint);
        if std::mem::take(&mut self.packer.fresh_sky) && self.sky_fade.0 > 0.0 && self.drawn {
            // The first plane over the open sky drawn so far: it eases in from that sky.
            self.renderer.set_sky_lift(1.0);
            *self.sky_fade.1 = Some(self.presenter_now.unwrap_or_else(Instant::now));
        }
        if let Some(sv) = self.sunvis.as_mut() {
            let packer = &*self.packer;
            let snapshot = || {
                let canopy = packer.light.as_ref().map(|l| &l.canopy);
                Snapshot::of(view, &packer.stands, &packer.animals, canopy, p.drape_cords.on())
            };
            sv.after_pack(self.clock_s, p.sun, snapshot, self.renderer);
        }
        if *self.awaiting_light {
            let pending = self.packer.light_pending() || self.sunvis.as_ref().is_some_and(|s| s.pending());
            if pending {
                *self.last_pack_ms = started.elapsed().as_secs_f64() * 1e3;
                return false;
            }
            *self.awaiting_light = false;
            if let Err(e) = restore_sky(self.founding_sky, self.renderer) {
                eprintln!("cubarium voxel: restoring the sky after founding: {e:#}");
            }
        }
        if !self.packer.published_poses && let Some(track) = self.figure_track.as_mut() {
            let (first, cells) = self.packer.figure_models.pending();
            if !cells.is_empty() {
                if !self.renderer.put_figure_models(first, cells) {
                    eprintln!("cubarium voxel: the model pass is full; new animal models are not drawn");
                }
                self.packer.figure_models.uploaded();
            }
            track.push(view.tick, &self.packer.figure_specs, self.clock_s);
            // The flat tier moves its figures at the next tick's clock.
            *self.figure_tick = None;
        }
        let packer = &mut *self.packer;
        lap!("sunvis");
        for (plane, from, to, boxes) in packer.plane_notes.drain(..) {
            self.renderer.note_plane_change(plane, from, to, boxes);
        }
        let marks = self.marks;
        self.renderer.stage(slow, |out| {
            let Some((feed_styles, feed_curves, feed_key)) = marks else {
                return packer.fill_with(view, p.width, p.height, p.depth, out, hint);
            };
            // RF-SWITCH: the GPU world composes marks with the encoder's style slots, so the
            // style plane and emit curves are its table, never the packer's palette.
            let VoxelStaging { plants, voxels, roof, styles, glyphs, sky, canopy, glow, poses, emit_curves, write, regions, owed, carried, styles_key } = out;
            packer.fill_with(
                view,
                p.width,
                p.height,
                p.depth,
                VoxelStaging { plants, voxels, roof, styles: &mut *styles, glyphs, sky, canopy, glow, poses, emit_curves: &mut *emit_curves, write, regions, owed, carried, styles_key: &mut *styles_key },
                hint,
            );
            let n = feed_styles.len().min(styles.len());
            styles[..n].copy_from_slice(&feed_styles[..n]);
            styles[n..].fill(VoxelStyle::default());
            *emit_curves = *feed_curves;
            *styles_key = feed_key;
        });
        lap!("stage");
        let atmosphere = if p.sky_gradient && view.atmosphere_m3 > 0.0 {
            (view.atmosphere_m3 as f32 / 1.5).clamp(0.1, 1.0)
        } else {
            0.0
        };
        // A weather preview draws its own weather, not the world's shower.
        let raining = view.is_raining() && !self.weather_preview;
        let rain_tick = if p.sky_gradient && (raining || self.force_rain) {
            view.tick as f32
        } else {
            0.0
        };
        self.renderer.update_weather(atmosphere, rain_tick);
        lap!("update weather");
        if self.tops.0 != Some(view.terrain_version) {
            // DIG-512: a patched edit's columns alone, from the tops of the version it
            // patched; anything else, every column.
            let n = (p.width * p.depth) as usize;
            let floor = match &self.packer.tops_patch {
                Some((from, to, cols)) if self.tops.0 == Some(*from) && *to == view.terrain_version && self.tops.1.len() == n => {
                    super::weather::patch_column_tops(view, &mut self.tops.1, cols)
                }
                _ => {
                    let (tops, floor) = super::weather::column_tops(view);
                    self.tops.1 = tops;
                    floor
                }
            };
            self.tops.0 = Some(view.terrain_version);
            self.renderer.set_fog_floor(floor);
        }
        lap!("column tops");
        if !self.weather_preview {
            let mut w = view.weather;
            if self.force_rain && w.mode == cubarium_voxel::weather::RainMode::Clear {
                w.mode = cubarium_voxel::weather::RainMode::Shower;
                w.rain_m_per_s = cubarium_gpu::weather::R0;
            }
            let tops = &self.tops.1;
            self.renderer.set_weather(super::weather::weather_of(&w, |x, z| {
                super::weather::top_of(tops, p.width, x, z)
            }));
        }
        self.renderer.set_water_visible(self.packer.wet);
        lap!("weather");
        *self.ticks_staged += 1;
        *self.staged_tick = Some(view.tick);
        done(self.pack_ms, self.last_pack_ms);
        true
    }
}

/// One tick's world as texels: the stage loop, and what it keeps between ticks.
///
/// **The full pack.** Every voxel once, in the world's own order, for material and water;
/// then only the cells a stand or an animal stamped, in texture order; then the vine's
/// tile cells. It is what a first tick, an unpatched terrain edit or another world packs, and what
/// the oracle packer ([`Packer::full_only`]) packs every tick.
///
/// **The change-only pack** (the live one). The packer keeps the texels it last packed
/// (`master`, texture order) and the style table as a persistent [`Palette`], so a texel
/// whose drawing did not change keeps its bytes and its slot. Each tick it gathers the
/// cells something may have changed in — free water (the world's wet set and the cells
/// that were wet), pore water (a diff over the soil columns' pore bytes), the stands' dirty cells and
/// their crown neighbours, the plant cells under canopy columns that moved, the animals'
/// cells before and after, the vine's cells when its key moved — composes each one
/// exactly as the full pack would, and marks the brick of every texel that changed. Only
/// owed bricks go into the staging buffer ([`cubarium_gpu::voxel::write_upload`]).
///
/// **What it keeps for both.** The roof table is a function of the terrain alone, so it is
/// built when the terrain moves and copied into a staging buffer only when that buffer
/// does not hold it yet (`cubarium_gpu::voxel::SlowPlanes`); the glyph atlas is a
/// function of the projection and is built once; the style table, the canopy plane and
/// the glow volume are slow planes keyed by their own versions.
struct Packer {
    effects: crate::voxel::effects::Effects,
    /// The CPU presenter's own stand decomposition, rebuilt once per staged tick.
    stands: Stands,
    /// The frame's animals on the same grid, rebuilt per staged tick (round 5c).
    animals: Animals,
    /// The baked voxel models, or `None` for the dev-mode glyphs.
    models: Option<Arc<ModelLibrary>>,
    /// Animals drawn as models by the model pass (H2) rather than stamped here: the grid
    /// then holds carcasses and specimens alone, and the animals become `figure_specs`.
    figures: bool,
    published_poses: bool,
    figure_models: FigureModels,
    figure_specs: Vec<Spec>,
    /// FINE-VOXEL trial, SHREDDER-APP: the adults that may be drawn fine (every lineage's;
    /// the presenter draws those whose species has a fine model), and whether each is eating.
    fine_animals: Vec<FineAnimal>,
    vine_source: Option<Arc<crate::voxel::vine_fine::live::Source>>,
    fine_bloomcrowns: Vec<u64>,
    /// RF-SWITCH 4b: the fine bloomcrowns as the encoder's instances (`plant` is the slot),
    /// when a fed pack sent them; `None`: the plant tracker's slots ([`Packer::plants`]).
    fed_plants: Option<Arc<Vec<PlantSlot>>>,
    /// COVER-WIRE: the covered faces the cover looks draw, as of the last pack (`None`: the
    /// switch is off), for the presenter's [`crate::voxel::cover_feed::CoverBuilder`].
    cover_faces: Option<Arc<crate::voxel::cover_feed::CoverFaces>>,
    /// A capture's own cells for some animals, by id, in place of their baked model
    /// ([`VoxelGpuSink::set_figure_cells`]; the FEED-RIG flipbook arm).
    figure_cells: rustc_hash::FxHashMap<u64, Arc<Vec<crate::voxel::model::ModelCell>>>,
    /// This tick's emitting figure cells, for the glow volume.
    figure_emitters: Vec<((u32, u32, u32), [f32; 3])>,
    /// Unsimulated animals drawn from the models' `specimens` (`voxel_specimens` only).
    specimens: Vec<Specimen>,
    /// The GPU style table: one slot per style some texel draws with.
    palette: Palette,
    /// Which species face slots each model cell draws with ([`SpeciesFaces`]).
    species: SpeciesFaces,
    /// This tick's style key per `Stands` style index, and per `Animals` style index
    /// (stamped with the tick, `keys_tick`), so a style is resolved once a tick.
    plant_keys: Vec<(u64, StyleKey)>,
    animal_keys: Vec<(u64, StyleKey)>,
    keys_tick: u64,
    /// Texels that had to draw with slot 0 because the frame wanted more than
    /// [`MAX_STYLES`] distinct styles at once.
    style_overflow: u64,
    /// The roof table in texture order, for the terrain in [`Packer::roof_materials`].
    roof: Vec<u8>,
    /// The materials `roof` was built from, and their `terrain_version`. The version says
    /// when the terrain moved in one world, but two worlds can share a version (a fresh
    /// world starts at zero, as the empty founding world does), so the materials
    /// themselves are compared too, as bytes.
    roof_materials: Vec<Material>,
    /// Retained so identity remains valid while testing the next snapshot's terrain.
    roof_snapshot: Option<Arc<Vec<Material>>>,
    #[cfg(test)]
    terrain_compares: u64,
    roof_version: Option<u64>,
    /// The runtime identity of the world `roof_materials` is of ([`VoxelView::terrain_cache_key`],
    /// or a snapshot's [`PackSnapshot::world_id`]): a terrain patch is only for the same world.
    roof_world: Option<u64>,
    /// DIG-PATH: a listed terrain edit patches the pack where it moved
    /// ([`Packer::patch_terrain`]); off, every terrain edit packs in full (today's path before
    /// DIG-PATH, kept for measurement and as the oracle's path).
    terrain_patch: bool,
    /// DIG-512: a patched terrain edit restamps only the stands it can reach
    /// ([`crate::voxel::stand::Stands::terrain_flipped`]); off, the stands start again from nothing on every
    /// terrain edit (DIG-PATH's path, kept for measurement).
    stand_patch: bool,
    /// DIG-512: the last pack's terrain patch as the weather's column tops read it: the
    /// terrain version it patched from and to, and the columns (`x + z·width`) it changed.
    tops_patch: Option<(u64, u64, Vec<u32>)>,
    /// What the last pack did with the terrain.
    last_terrain: TerrainPack,
    /// The terrain changes packed since the free camera's core last took them
    /// ([`Packer::take_core_terrain`]): what its slicer sky fan recasts.
    core_terrain: CoreTerrain,
    /// RB-UNTANGLE: where mesh classes changed since the free camera's core last took them
    /// ([`Packer::take_core_shape`]): the only tiles whose meshes it brings up again.
    core_shape: CoreShape,
    /// Bumped every time `roof` is rebuilt: the key its plane is uploaded under.
    roof_key: u64,
    /// SKY-PLANES: the roof's and the sky's changes since the renderer last took them, as
    /// `(plane, from key, to key, boxes)` ([`VoxelRenderer::note_plane_change`]).
    plane_notes: Vec<(usize, u64, u64, Vec<cubarium_gpu::voxel::PlaneBox>)>,
    /// The whole glyph plane, atlas and zero tail, built once.
    glyphs: Vec<u8>,
    /// Scratch: the overlay's texture indices.
    overlay: Vec<u32>,
    /// This tick's latticevine cells (`crate::voxel::vine`), for the tile layer, and the
    /// tiled ones by texture index. `vines` is `vines_raw`, the cover's own, with the
    /// flowers GLOW-EASE still holds put back.
    vines: Vec<VineCell>,
    vines_raw: Vec<VineCell>,
    vine_at: rustc_hash::FxHashMap<u32, VineCell>,
    /// The vine key the tile cells were built under ([`crate::voxel::stand::vine_key`]),
    /// and whether this tick rebuilt them.
    vine_key: Option<u64>,
    vines_moved: bool,
    /// Whether the latticevine is the tile layer (textures on) rather than plain cells.
    vine_tiles: bool,
    /// The staged volume serves only the render core.
    core_vines: bool,
    /// Faces to draw instead of the flora's own cover: a fixture posing spur phases and
    /// dormancy by hand.
    cover_override: Option<Vec<FaceDraw>>,
    /// The lit tier's planes (`super::light`), or `None` in the flat tier, which packs
    /// neither.
    light: Option<LightPlanes>,
    /// Whether the last fill left any free water (the lit tier animates it).
    wet: bool,
    /// The first sky plane has just been taken in over the open sky (`Stager::stage` eases
    /// it in).
    fresh_sky: bool,
    /// The glowcap candle, when it runs (lit tier, emission on, `candle_min` below 1).
    candle: Option<Candle>,
    /// This tick's candle curve for each flora stand (its index in `FloraView::stands`):
    /// a glowcap's ([`Candle::class_of`]), `0` for every other stand.
    candle_class: Vec<u8>,
    /// Whether a tick packs only what changed (the live pack) or everything (the oracle
    /// the change-only pack is held to).
    incremental: bool,
    /// The plant pass's cells between ticks, when plants are models (`[figures] plants`).
    plants: Option<plants::PlantTracker>,
    /// GLOW-EASE (lit tier, emission on): every emitting cell's ramp, and what the cells
    /// ramping out still draw ([`Hold`]), the cells to compose again because a hold began
    /// or ended, and the vine holds the vines were last put together with.
    ease: Option<GlowEase>,
    ease_holds: rustc_hash::FxHashMap<u32, Hold>,
    ease_dirty: Vec<u32>,
    ease_vine_holds: Vec<VineCell>,
    ease_targets: Vec<EaseTarget>,
    ease_fill: rustc_hash::FxHashMap<u32, f64>,
    /// GLOW-EASE round 2 (both tiers): the plant cells part way through a style swap and
    /// the vine cells part way through a tile swap, and the presenter's clock of this pack.
    style_fades: StyleFades,
    vine_fades: VineFades,
    fade_now: f64,
    /// RB-PACK-3-STYLES: a cap on the slots [`StyleFades::begin`] is given, so a test can make
    /// swaps contend for room on a small world as they do on a large one.
    #[cfg(test)]
    style_room_cap: Option<usize>,
    /// The cells whose colour or tile swap began this pack, as voxels drawn at (a flush
    /// vine's rock face, not its air cell): for captures.
    switched: Vec<u32>,
    /// Round 3: the vine cells whose waiting third tile began fading in this pack (their
    /// texels go back to their own tile): packed again.
    vine_restarted: Vec<u32>,
    /// The change-only pack's state.
    delta: Delta,
    /// RB-PACK: the stands start again from nothing every pack ([`Packer::full_only`]).
    stands_from_nothing: bool,
}

/// What the change-only pack keeps between ticks.
#[derive(Default)]
struct Delta {
    /// The texels last packed, texture order, and which of them draw with a style slot.
    master: Vec<VoxelTexel>,
    keyed: Vec<u64>,
    /// The next fill packs in full (first tick, unpatched terrain edit, another world).
    full: bool,
    /// RB-PACK: a bit per texel whose packed free-water byte is not zero (kept wherever
    /// `master` is written), and how many; the wet set's cells (scratch).
    wet_bits: Vec<u64>,
    wet_count: usize,
    wet_cells: Vec<usize>,
    /// RB-PACK: per terrain column `z · width + x`, the pore bytes its rows were packed
    /// with, as the soil's own row ranges ([`cubarium_voxel::soil::Soil::column_fills`],
    /// ascending; a row no range covers packed `pore_byte(0)`), and where each column's
    /// ranges start in `pore_segs` (one more entry at the end).
    pore_segs: Vec<PoreSeg>,
    pore_at: Vec<u32>,
    /// Scratch: a column's ranges read again, the next lists when a column's ranges moved,
    /// and a bit per column to read again this pack.
    pore_scratch: Vec<PoreSeg>,
    pore_next: Vec<PoreSeg>,
    pore_next_at: Vec<u32>,
    pore_cols: Vec<u64>,
    /// RB-PACK: the free and pore water journals' keys at the last fill, for a view that
    /// has them (a live world's): the next fill compares only the bricks changed since.
    free_key: Option<(u64, u64)>,
    soil_key: Option<(u64, u64)>,
    /// Last tick's animal cells, texture order.
    animals: Vec<u32>,
    /// This tick's cells to compose, and a bit per texel so each is listed once.
    dirty: Vec<u32>,
    dirty_bits: Vec<u64>,
    /// Columns (`z · width + x`) whose plant cells this tick's canopy moved.
    canopy_cols: Vec<u32>,
    /// Scratch for the two-phase palette update.
    changed: Vec<(u32, VoxelTexel, Option<StyleKey>)>,
    /// Texels that wanted a style when every slot was live, and draw with slot 0 (or a
    /// candle copy's steady style) meanwhile: composed again every tick a slot is free.
    overflowed: Vec<u32>,
    /// DIG-PATH: the texels whose material a terrain patch changed, composed this pack.
    terrain_cells: Vec<u32>,
    /// RB-UNTANGLE (Astra flaw 4): the 8³ bricks where a texel's mesh class changed this
    /// pack (terrain, or a stamped plant or animal part: `mesher::class_of`), and whether the
    /// last fill was full (every class may have changed).
    shape: Vec<u32>,
    last_full: bool,
}

/// RB-PACK: one row range of a column's pore bytes ([`Delta::pore_segs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PoreSeg {
    lo: u32,
    hi: u32,
    b: u8,
}

/// RB-PACK: column `col`'s pore ranges, as `view`'s soil reads them, onto `out` (nothing
/// for a view without soil: every row fills 0).
fn pore_column(view: &VoxelView<'_>, col: usize, out: &mut Vec<PoreSeg>) {
    if let Some(soil) = view.soil() {
        soil.column_fills(&view.config.materials, col, |lo, hi, fill| out.push(PoreSeg { lo, hi, b: pore_byte(fill) }));
    }
}

/// RB-PACK: `mark(lo, hi)` for every maximal row range where columns `old` and `new`
/// ([`PoreSeg`] lists) hold different bytes; a row neither covers is `zero`.
fn pore_diff(old: &[PoreSeg], new: &[PoreSeg], zero: u8, mut mark: impl FnMut(u32, u32)) {
    fn piece(s: &[PoreSeg], i: &mut usize, y: u32, zero: u8) -> (u8, u32) {
        while *i < s.len() && s[*i].hi < y {
            *i += 1;
        }
        match s.get(*i) {
            Some(g) if g.lo <= y => (g.b, g.hi),
            Some(g) => (zero, g.lo - 1),
            None => (zero, u32::MAX),
        }
    }
    let (mut i, mut j, mut y) = (0, 0, 0u32);
    loop {
        let (bo, eo) = piece(old, &mut i, y, zero);
        let (bn, en) = piece(new, &mut j, y, zero);
        let end = eo.min(en);
        if bo != bn {
            mark(y, end);
        }
        if end == u32::MAX {
            break;
        }
        y = end + 1;
    }
}

#[inline]
fn mark_in(bits: &mut [u64], list: &mut Vec<u32>, i: u32) {
    let (w, b) = ((i / 64) as usize, 1u64 << (i % 64));
    if bits[w] & b == 0 {
        bits[w] |= b;
        list.push(i);
    }
}

/// The terrain changes the packs made since the free camera's core last took them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum CoreTerrain {
    #[default]
    Nothing,
    /// Somewhere unknown (a full pack).
    Whole,
    /// In these boxes alone (a terrain patch's changed cells, one box per 8^3 brick column).
    Boxes(Vec<cubarium_gpu::wgpu_backend::render_core::skycut::CellBox>),
}

/// What a pack did with the terrain ([`VoxelGpuSink::last_terrain_pack`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TerrainPack {
    /// The terrain moved since the last pack.
    pub moved: bool,
    /// It was patched where it moved (DIG-PATH) rather than packed in full.
    pub patched: bool,
    /// The dirty 8^3 bricks the change record listed, and the cells in them whose material
    /// changed.
    pub bricks: usize,
    pub cells: usize,
    /// CPU ms of the terrain step (the patch, or the full path's roof, copy and glow).
    pub ms: f64,
}

impl Delta {
    #[inline]
    fn mark(&mut self, i: u32) {
        let (w, b) = ((i / 64) as usize, 1u64 << (i % 64));
        if self.dirty_bits[w] & b == 0 {
            self.dirty_bits[w] |= b;
            self.dirty.push(i);
        }
    }

    /// RB-PACK: keep [`Delta::wet_bits`] for texel `i` now packed as `t`.
    #[inline]
    fn set_wet(&mut self, i: usize, t: VoxelTexel) {
        let (w, b) = (i / 64, 1u64 << (i % 64));
        let was = self.wet_bits[w] & b != 0;
        let now = t.0[1] != 0;
        if was != now {
            self.wet_bits[w] ^= b;
            if now {
                self.wet_count += 1;
            } else {
                self.wet_count -= 1;
            }
        }
    }

    /// RB-PACK: [`Delta::wet_bits`] and its count from `master` whole.
    fn wet_from_master(&mut self) {
        self.wet_bits.clear();
        self.wet_bits.resize(self.master.len().div_ceil(64), 0);
        self.wet_count = 0;
        for (k, chunk) in self.master.chunks(64).enumerate() {
            let mut word = 0u64;
            for (j, t) in chunk.iter().enumerate() {
                if t.0[1] != 0 {
                    word |= 1 << j;
                }
            }
            self.wet_count += word.count_ones() as usize;
            self.wet_bits[k] = word;
        }
    }

    /// RB-PACK: every column's pore ranges read whole, nothing marked (a full fill packed
    /// every texel from the same view).
    fn pore_rebuild(&mut self, view: &VoxelView<'_>) {
        let c = view.config;
        let plane = c.width as usize * c.depth as usize;
        self.pore_segs.clear();
        self.pore_at.clear();
        self.pore_at.push(0);
        for col in 0..plane {
            pore_column(view, col, &mut self.pore_segs);
            self.pore_at.push(self.pore_segs.len() as u32);
        }
        self.pore_cols.clear();
        self.pore_cols.resize(plane.div_ceil(64), 0);
    }

    /// RB-PACK: read the pore ranges of every column (`all`) or of the columns
    /// [`Delta::pore_cols`] names again, mark every texel whose byte moved, and keep the
    /// rest. Returns how many columns it read.
    fn pore_update(&mut self, view: &VoxelView<'_>, all: bool) -> usize {
        let c = view.config;
        let (wu, hu, du) = (c.width as usize, c.height as usize, c.depth as usize);
        let plane = wu * du;
        if self.pore_at.len() != plane + 1 {
            self.pore_rebuild(view);
            return plane;
        }
        let zero = pore_byte(0.0);
        let Delta { pore_segs, pore_at, pore_scratch: pore_col, pore_next, pore_next_at, pore_cols, dirty, dirty_bits, .. } = self;
        let mut mark = |col: usize, old: &[PoreSeg], new: &[PoreSeg]| {
            let (x, z) = (col % wu, col / wu);
            pore_diff(old, new, zero, |lo, hi| {
                for y in lo as usize..(hi as usize + 1).min(hu) {
                    mark_in(dirty_bits, dirty, ((z * hu + y) * wu + x) as u32);
                }
            });
        };
        let mut read = 0;
        // Each column read again in place while its ranges keep their rows (the soil's
        // layout held); the lists are laid out again only when some column's moved.
        let mut moved = false;
        let mut each = |col: usize, pore_segs: &mut Vec<PoreSeg>, moved: &mut bool| {
            pore_col.clear();
            pore_column(view, col, pore_col);
            let (a, b) = (pore_at[col] as usize, pore_at[col + 1] as usize);
            let old = &mut pore_segs[a..b];
            if old.len() == pore_col.len() && old.iter().zip(pore_col.iter()).all(|(o, n)| (o.lo, o.hi) == (n.lo, n.hi)) {
                if *old != pore_col[..] {
                    mark(col, old, pore_col);
                    old.copy_from_slice(pore_col);
                }
                false
            } else {
                mark(col, old, pore_col);
                *moved = true;
                true
            }
        };
        if all {
            for col in 0..plane {
                if each(col, pore_segs, &mut moved) {
                    pore_cols[col / 64] |= 1 << (col % 64);
                }
            }
            read = plane;
        } else {
            for k in 0..pore_cols.len() {
                let mut word = std::mem::take(&mut pore_cols[k]);
                while word != 0 {
                    let col = k * 64 + word.trailing_zeros() as usize;
                    word &= word - 1;
                    read += 1;
                    if each(col, pore_segs, &mut moved) {
                        pore_cols[col / 64] |= 1 << (col % 64);
                    }
                }
            }
        }
        if moved {
            // The columns left marked are the ones whose ranges moved: read them into the
            // lists laid out again.
            pore_next.clear();
            pore_next_at.clear();
            pore_next_at.push(0);
            for col in 0..plane {
                if pore_cols[col / 64] & (1 << (col % 64)) != 0 {
                    pore_column(view, col, pore_next);
                } else {
                    pore_next.extend_from_slice(&pore_segs[pore_at[col] as usize..pore_at[col + 1] as usize]);
                }
                pore_next_at.push(pore_next.len() as u32);
            }
            std::mem::swap(pore_segs, pore_next);
            std::mem::swap(pore_at, pore_next_at);
        }
        pore_cols.fill(0);
        read
    }

    /// RB-PACK: read the columns of brick column `(bx, bz)` again at this fill.
    fn pore_brick_cols(&mut self, bx: usize, bz: usize, w: usize, d: usize) {
        let k = cubarium_gpu::voxel::BRICK as usize;
        for z in bz * k..(bz * k + k).min(d) {
            for x in bx * k..(bx * k + k).min(w) {
                self.pore_read_again(z * w + x);
            }
        }
    }

    /// RB-PACK: read column `col`'s pore ranges again at the next change-only fill.
    #[inline]
    fn pore_read_again(&mut self, col: usize) {
        if let Some(w) = self.pore_cols.get_mut(col / 64) {
            *w |= 1 << (col % 64);
        }
    }

    #[inline]
    fn is_keyed(&self, i: usize) -> bool {
        self.keyed[i / 64] & (1 << (i % 64)) != 0
    }

    #[inline]
    fn set_keyed(&mut self, i: usize, on: bool) {
        let b = 1u64 << (i % 64);
        if on {
            self.keyed[i / 64] |= b;
        } else {
            self.keyed[i / 64] &= !b;
        }
    }
}

/// One texel as the shader resolves it: its material, part, glyph and water bytes, and
/// what its fourth byte means — a style slot's contents and candle curve, or a raw byte.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Resolved {
    Styled([u8; 3], VoxelStyle, u8),
    Raw([u8; 4]),
}

/// The lit tier's emitters ([`crate::voxel::LightConfig`]'s `emission`, `glow`,
/// `glow_reach`). Off in the flat tier whatever the config says.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Emission {
    on: bool,
    glow: f32,
    reach: u32,
    /// The glowcap candle (`[light] candle_min`, `candle_period_s`).
    candle: Candle,
    /// GLOW-EASE's knobs (`crate::voxel::glow_ease`).
    ease: Ease,
    /// GLOW-EASE round 2: `[light] colour_fade_s` (`crate::voxel::colour_fade`), both tiers.
    colour_fade_s: f32,
}

impl Emission {
    pub(crate) const OFF: Emission = Emission {
        on: false,
        glow: 0.0,
        reach: 0,
        candle: Candle {
            min: 1.0,
            period_s: 0.0,
        },
        ease: Ease::STEPS,
        colour_fade_s: 0.0,
    };

    fn of(cfg: &VoxelConfig) -> Emission {
        Emission {
            on: cfg.lighting == Lighting::Lit && cfg.light.emission,
            glow: cfg.light.glow.max(0.0),
            reach: cfg.light.glow_reach,
            candle: Candle::of(&cfg.light),
            ease: Ease::of(&cfg.light),
            colour_fade_s: cfg.light.colour_fade_s,
        }
    }
}

/// What the packer keeps for the lit tier.
struct LightPlanes {
    /// The sky plane the images should hold, in texture order: open sky everywhere until
    /// the worker's first plane arrives.
    sky: Vec<u8>,
    /// Bumped whenever `sky` changes: the key its plane is uploaded under.
    sky_key: u64,
    /// The id of the newest terrain submitted to the worker; a plane under any other id is
    /// for a terrain that has since moved.
    submitted: u64,
    /// Whether the plane for the newest terrain has arrived.
    current: bool,
    /// Whether planes are baked at all ([`SkyBake::Never`]: the open sky stays).
    bake: bool,
    worker: SkyWorker,
    canopy: Canopy,
    /// The canopy plane, built in `prepare` from the flora and copied in `fill` when its
    /// key moves.
    canopy_plane: Vec<u8>,
    canopy_key: u64,
    /// The full pack's glow: one volume of every emitter at its candle's brightness.
    glow: Glow,
    /// The change-only pack's glow: one grid per candle curve, mixed each tick.
    glow_set: GlowSet,
    emission: Emission,
    /// This tick's emitting voxels and their colours (the full pack: at the candle's
    /// brightness; the change-only pack: at full, with their curve).
    emitters: Vec<((u32, u32, u32), [f32; 3])>,
    /// The change-only pack's emitters by source, kept until that source moves.
    stand_emitters: Vec<((u32, u32, u32), u8, [f32; 3])>,
    stand_emitter_cells: rustc_hash::FxHashSet<u32>,
    animal_emitters: Vec<((u32, u32, u32), u8, [f32; 3])>,
    vine_emitters: Vec<((u32, u32, u32), u8, [f32; 3])>,
}

/// What a cell GLOW-EASE is ramping out of still draws, so its emitting texels have
/// something to fade on (and its bloom with them).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    /// The cell still holds a plant part that no longer emits (a lantern gone unripe, a lip
    /// gone dark, a plain vine flower closed): its emitting glyph is kept.
    Glyph,
    /// The plant part is gone (eaten, died): the texel it was last drawn with, and its
    /// style, drawn where nothing else is.
    Ghost(VoxelTexel, Option<StyleKey>),
    /// A latticevine tile cell whose flower closed or went: the cell as it was, flower and
    /// all.
    Vine(VineCell),
}

/// The glyph plane never changes after construction: one key for the life of a renderer.
const GLYPHS_KEY: u64 = 0;

/// What [`Packer::overlay`] makes of a cell: its texel (slot byte not yet set) and the
/// style it draws with, if any.
type Composed = (VoxelTexel, Option<StyleKey>);

/// FINE-PLANTS: the stands of the species the fine pass draws by default
/// (`render.fine.plants`), into `out`: the encoder's list for a default config. Only a fed
/// world's plants carry what their fine models draw (`PlantSlot::fine`); the stamped path's
/// keep their coarse models.
pub(super) fn fine_bloomcrowns(flora: FloraView<'_>, out: &mut Vec<u64>) {
    let species = crate::voxel::fine_plants::species_of(&crate::voxel::FineConfig::default());
    out.clear();
    out.extend(flora.stands.iter().filter(|s| species.contains(&s.species)).map(|s| s.id));
}

/// SHREDDER-APP: an adult that may be drawn fine: its lineage, and whether the sim has it
/// eating (`Cropping` on its bite's tick, or its controller holding a feed between bites).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FineAnimal {
    pub id: u64,
    pub founder: cubarium_voxel_fauna::Founder,
    pub eating: bool,
    /// VEILHOUND-FINE: asleep (the sim's `Asleep`).
    pub asleep: bool,
    /// VEILHOUND-FINE: alert whatever it intends: a strike in progress, kept awake by a hit
    /// (`alert_ticks`), or braced in the guard stance.
    pub alert: bool,
    /// VEILHOUND-FINE: the intent it holds (its lineage's menu name; empty: none), which a rig's
    /// `upright_intents` may read as alert too.
    pub intent: &'static str,
    /// VEILHOUND-DISPLAY: it stands at a meeting's display now
    /// ([`cubarium_voxel_fauna::FaunaView::displaying`]): a rig with a `display_clip` plays it.
    pub displaying: bool,
    /// VEILHOUND-CLIPS: the call it made at its current decision sample (its lineage's call
    /// kind by name, `calls::kinds_of`; empty: none, or the sample is over), which a rig's
    /// `howl_calls` may read as calling its pack. The sim's call is one tick's emission; its
    /// intent record (`IntentRecord::executed.call`) holds it until the next sample, one
    /// controller period on.
    pub call: &'static str,
    /// VEILHOUND-FINE: the share of its whole drawn lifespan lived (VH-AGES: its age since
    /// birth over its whole lifespan since birth, a founder's age on arrival in both), 0..255
    /// for 0..1 (0 with no lifespan), rounded: a rig's age stages read it only when `lived` is
    /// unknown (fixtures).
    pub age: u8,
    /// VEILHOUND-FIX, VH-AGES: its age since birth and its whole lifespan since birth in
    /// ticks, unrounded (`[0, 0]`: unknown, `age` decides): a rig's age stages pick its chain
    /// by their share ([`FineAnimal::has_reached`]).
    pub lived: [u64; 2],
    /// BELLWING-LOOK: in powered flight (`MobilityMode::Fly`): a rig plays its walk clip (its
    /// wing beat) whether the body moves or not.
    pub airborne: bool,
    /// BELLWING-LOOK: its nectar pigment (`Animal::pigment`: magenta, amber), each 0..255 for
    /// 0..1: which colour row a tinted rig draws it in.
    pub pigment: [u8; 2],
    /// BELLWING-PERCH: perched under a roof (a crown's underside, an overhang): the roof's
    /// height above its anchor, millimetres (its sim body's height: it hangs with its top there).
    pub hang_mm: Option<u16>,
    /// BELLWING-WALL: perched on a wall's face (the sim's vine-face perch): the face and its
    /// heading and height, which a rig with a landing turns its landed pose onto.
    pub cling: Option<cubarium_gpu::fine_pose::Cling>,
}

impl FineAnimal {
    /// A body on the ground with no pigment (tests and fixtures).
    pub fn plain(id: u64, founder: cubarium_voxel_fauna::Founder, eating: bool) -> FineAnimal {
        FineAnimal { id, founder, eating, airborne: false, pigment: [0; 2], asleep: false, alert: false, intent: "", displaying: false, call: "", age: 0, lived: [0; 2], hang_mm: None, cling: None }
    }

    /// VEILHOUND-FIX, VH-AGES: whether it has reached the share `from` of its whole lifespan,
    /// so draws a rig's age stage from there (at the share it has; a tick before, not; no
    /// lifespan, never). From its ticks when known (unrounded: `age` is rounded to 1/255),
    /// else from `age`.
    pub fn has_reached(&self, from: f64) -> bool {
        match self.lived {
            [0, 0] => f64::from(self.age) / 255.0 >= from,
            [_, 0] => false,
            [age, life] => age as f64 / life as f64 >= from,
        }
    }

    /// VH-AGES: the age stage it draws of `stages` (each `(model, from)`, in order of `from`):
    /// the last it has reached ([`FineAnimal::has_reached`]); `None`, none (the young rig).
    pub fn age_stage(&self, stages: &[(usize, f64)]) -> Option<usize> {
        stages.iter().rev().find(|&&(_, from)| self.has_reached(from)).map(|&(model, _)| model)
    }
}

/// FINE-VOXEL trial, SHREDDER-APP: every adult (its founder's model's largest bin in
/// `models`) of every lineage, its lineage and whether it is eating, into `out`. Which of them
/// are drawn fine is the presenter's (the species with a fine model).
pub(super) fn fine_animals(fauna: FaunaView<'_>, models: Option<&ModelLibrary>, out: &mut Vec<FineAnimal>) {
    out.clear();
    let Some(lib) = models else { return };
    out.extend(fauna.animals.iter()
        .filter_map(|a| {
            let founder = a.founder?;
            // RS-DRAW: the skewgaze has no coarse model and so no size bins: every body of it
            // is drawn fine (its rig draws at its own size). BODY-DRAW: nor has the colonist (its
            // figure pass body); it is drawn fine when its rig is loaded (`render.fine.
            // colonist_bodies`). Any other lineage without a coarse model stays out of the fine pass.
            let length = fauna.config.founder(founder).body_at(a.body).length_m;
            match lib.animal(founder) {
                Some(model) => crate::voxel::model::nearest(model.bins.iter().map(|b| b.length_m), length)
                    .is_some_and(|i| i + 1 == model.bins.len()),
                None => matches!(founder, cubarium_voxel_fauna::Founder::Skewgaze | cubarium_voxel_fauna::Founder::Colonist),
            }
                // Eating: its bite's tick (`Cropping`) or holding still to feed between bites
                // (the controller's feed held; the sim marks only the due tick `Cropping`).
                .then_some(FineAnimal {
                    id: a.id,
                    founder,
                    eating: a.state == cubarium_voxel_fauna::State::Cropping || a.founder_state.held.feed > 0.0,
                    airborne: a.mobility.mode == cubarium_voxel_fauna::MobilityMode::Fly,
                    pigment: a.pigment.map(|p| (p.clamp(0.0, 1.0) * 255.0).round() as u8),
                    asleep: a.state == cubarium_voxel_fauna::State::Asleep,
                    alert: a.strike.is_some() || a.alert_ticks > 0 || a.stance == cubarium_voxel_fauna::perception::stance::GUARD,
                    intent: cubarium_voxel_fauna::intent::menu_of(founder).named.get(usize::from(a.intent.held)).map_or("", |c| c.name),
                    displaying: fauna.displaying(a.id),
                    call: call_of(&fauna, founder, a),
                    // VH-AGES: drawn by its age since birth, a founder's included.
                    age: age_share(a.age_since_birth_ticks(), a.whole_lifespan_ticks()),
                    lived: [a.age_since_birth_ticks(), a.whole_lifespan_ticks()],
                    hang_mm: (a.mobility.mode == cubarium_voxel_fauna::MobilityMode::Perched
                        && a.mobility.perch.is_some_and(|p| p.kind == cubarium_voxel_fauna::PerchKind::Underside))
                        .then(|| (fauna.config.founder(founder).body_at(a.body).height_m * 1000.0).round().clamp(0.0, 65535.0) as u16),
                    cling: cling_of(a),
                })
        }));
}

/// BELLWING-WALL: the wall body `a` clings to, when it is perched on a vine-covered side face
/// (the sim's [`cubarium_voxel_fauna::PerchAnchor::Vine`]; an underside is a roof, not a wall).
pub fn cling_of(a: &cubarium_voxel_fauna::Animal) -> Option<cubarium_gpu::fine_pose::Cling> {
    use cubarium_voxel_flora::FaceDir;
    if a.mobility.mode != cubarium_voxel_fauna::MobilityMode::Perched {
        return None;
    }
    let cubarium_voxel_fauna::PerchAnchor::Vine(face) = a.mobility.perch?.anchor else { return None };
    let into = match face.dir {
        FaceDir::PosX => [-1, 0],
        FaceDir::NegX => [1, 0],
        FaceDir::PosZ => [0, -1],
        FaceDir::NegZ => [0, 1],
        FaceDir::Down => return None,
    };
    Some(cubarium_gpu::fine_pose::Cling { cell: [face.x, face.y, face.z], into, heading: a.pose.heading_rad as f32, base_m: a.pose.y_m as f32 })
}

/// VEILHOUND-CLIPS: the call body `a` made at its current decision sample, by kind name
/// ([`FineAnimal::call`]): its intent record's executed call while that sample is current (less
/// than a controller period old), else none.
fn call_of(fauna: &FaunaView<'_>, founder: cubarium_voxel_fauna::Founder, a: &cubarium_voxel_fauna::Animal) -> &'static str {
    let Some(k) = usize::from(a.intent.executed.call).checked_sub(1) else { return "" };
    let period = fauna.config.manifest(founder).controller_period_s;
    let current = (fauna.tick.saturating_sub(a.intent.sample_tick) as f64) * cubarium_voxel::DT < period.max(cubarium_voxel::DT);
    if current { cubarium_voxel_fauna::calls::kinds_of(founder).get(k).copied().unwrap_or("") } else { "" }
}

/// POSE-FAR: [`crate::voxel::figure::FigureSight`] of the free camera's `view`, with the
/// `(pose, shadow)` least sizes in pixels.
fn figure_sight(view: &cubarium_gpu::wgpu_backend::render_core::CoreView, (min_px, shadow_min_px): (f64, f64)) -> crate::voxel::figure::FigureSight {
    let len = |v: [f32; 3]| f64::from(v.iter().map(|x| x * x).sum::<f32>().sqrt());
    // A perspective ray steps `dir_x` a pixel at unit view depth; parallel rays step their
    // origin `origin_x` a pixel, everywhere (`mesh_core::px_reach`).
    let (step, flat) = (len(view.rays.dir_x), len(view.rays.origin_x));
    // The side and near planes from the view-projection's rows (clip x and y in -w..w, wgpu's
    // z in 0..w): left, right, bottom, top, near; each scaled to a unit normal.
    let m = view.view_proj;
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]].map(f64::from);
    let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
    let planes = [
        std::array::from_fn(|i| r3[i] + r0[i]),
        std::array::from_fn(|i| r3[i] - r0[i]),
        std::array::from_fn(|i| r3[i] + r1[i]),
        std::array::from_fn(|i| r3[i] - r1[i]),
        r2,
    ]
    .into_iter()
    .filter_map(|p: [f64; 4]| {
        let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        (n > 0.0).then(|| p.map(|v| v / n))
    })
    .collect::<Vec<_>>();
    // A development switch, off by default: `CUBARIUM_FIGURE_KEEP_PLANES=1` adds the plane and
    // draw-distance tests. At World 5's opening view they leave out ~1 % of the animals, and
    // the water's reflections showed some of those (up to 16 levels in a few hundred pixels):
    // a look change, so not on until the reflections are part of the test.
    static PLANES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *PLANES.get_or_init(|| std::env::var("CUBARIUM_FIGURE_KEEP_PLANES").is_ok_and(|v| v == "1"));
    let planes = if on { planes } else { Vec::new() };
    let draw_distance = if on { f64::from(view.haze_full.max(0.0)) } else { 0.0 };
    let b = view.bend;
    crate::voxel::figure::FigureSight {
        planes,
        bend: [b.at[0], b.at[1], if b.is_flat() { 0.0 } else { b.k }, b.flat].map(f64::from),
        draw_distance,
        eye: view.eye.map(f64::from),
        forward: view.forward.map(f64::from),
        focal_px: if step > 0.0 { 1.0 / step } else { 0.0 },
        flat_px: if step > 0.0 || flat <= 0.0 { 0.0 } else { 1.0 / flat },
        min_px,
        shadow_min_px,
    }
}

/// POSE-FAR, the size log: the posed bodies (`picks`) by how many pixels across the largest
/// copy of each spans in the picture `keep` describes, a row a species (`names`: the fine
/// animals'; the rest by their sphere's radius).
fn figure_size_table(
    keep: &crate::voxel::figure::FigureKeep, picks: &[crate::voxel::figure::PickFigure], names: &rustc_hash::FxHashMap<u64, String>, width: u32, depth: u32,
) -> String {
    const EDGES: [f64; 10] = [0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 16.0, 32.0];
    let mut rows: std::collections::BTreeMap<String, [u32; EDGES.len() + 2]> = Default::default();
    for p in picks {
        let reach = f64::from(p.centre.iter().map(|v| v * v).sum::<f32>().sqrt() + p.radius);
        let px = keep.view_px(p.pos.map(f64::from), reach, f64::from(p.radius), f64::from(width), f64::from(depth));
        let bin = match px {
            None => EDGES.len() + 1,
            Some(px) => EDGES.iter().position(|&e| px < e).unwrap_or(EDGES.len()),
        };
        let name = names.get(&p.id).cloned().unwrap_or_else(|| format!("r{:.0}", p.radius));
        rows.entry(name.clone()).or_default()[bin] += 1;
        rows.entry("all".into()).or_default()[bin] += 1;
    }
    let mut out = String::from("figure_sizes px: <0.5 <1 <1.5 <2 <3 <4 <6 <8 <16 <32 >=32 not-in-view");
    for (name, n) in rows {
        out.push_str(&format!("\nfigure_sizes {name}: {}", n.map(|v| v.to_string()).join(" ")));
    }
    out
}

/// VEILHOUND-FINE: the share `age` of `lifespan` ticks, 0..255 for 0..1 (0 with no lifespan).
/// VH-AGES: both since birth ([`cubarium_voxel_fauna::Animal::age_since_birth_ticks`],
/// [`cubarium_voxel_fauna::Animal::whole_lifespan_ticks`]), a founder's age on arrival in both.
pub fn age_share(age: u64, lifespan: u64) -> u8 {
    if lifespan == 0 {
        return 0;
    }
    ((age as f64 / lifespan as f64).clamp(0.0, 1.0) * 255.0).round() as u8
}

/// SHREDDER-APP: the fine figures this frame: each of `animals` whose species has a model in
/// `species`, with that model and, when its species is rigged, its pose (rows appended to
/// `rows`, its own species' driver stepped with that species' bodies `seen` alone). Its tests'
/// form: no heights ([`pose_fine_animals_at`]).
#[cfg(test)]
fn pose_fine_animals(
    rigged: &mut [FineRigged],
    species: &[(cubarium_voxel_fauna::Founder, usize)],
    animals: &[FineAnimal],
    seen: &[(u64, cubarium_voxel_fauna::Founder, [f32; 2])],
    now: f64,
    look: &cubarium_gpu::fine_pose::PoseLook,
    rows: &mut Vec<cubarium_gpu::frig::Rows>,
) -> Vec<(u64, usize, Option<(u32, u32)>)> {
    pose_fine_animals_at(rigged, species, animals, seen, &std::collections::HashMap::new(), now, look, rows)
}

/// SHREDDER-APP's fine figures this frame (as `pose_fine_animals` says), SKEWGAZE-GLIDE: with
/// the bodies' drawn `heights` (world voxels; a body missing from it has no vertical speed).
#[allow(clippy::too_many_arguments)]
fn pose_fine_animals_at(
    rigged: &mut [FineRigged],
    species: &[(cubarium_voxel_fauna::Founder, usize)],
    animals: &[FineAnimal],
    seen: &[(u64, cubarium_voxel_fauna::Founder, [f32; 2])],
    heights: &std::collections::HashMap<u64, f32>,
    now: f64,
    look: &cubarium_gpu::fine_pose::PoseLook,
    rows: &mut Vec<cubarium_gpu::frig::Rows>,
) -> Vec<(u64, usize, Option<(u32, u32)>)> {
    let mut posed: rustc_hash::FxHashMap<u64, (u32, u32)> = rustc_hash::FxHashMap::default();
    let eating: rustc_hash::FxHashMap<u64, bool> = animals.iter().map(|a| (a.id, a.eating)).collect();
    // VEILHOUND-FINE, VH-AGES: a body of a species with age stages draws the last it has
    // reached (RS-DRAW: and a landed body of a species with a perched chain draws that).
    let mut old_model: rustc_hash::FxHashMap<u64, usize> = rustc_hash::FxHashMap::default();
    for r in rigged.iter_mut() {
        let (founder, body) = (r.founder, r.body);
        let mine: Vec<_> = seen.iter()
            .filter(|s| r.takes(s.0, s.1))
            .map(|&(id, _, pos)| cubarium_gpu::fine_pose::Seen { id, pos, eating: eating.get(&id).copied().unwrap_or(false) })
            .collect();
        let of = || animals.iter().filter(move |a| body_takes(founder, body, a.id, a.founder));
        let states = cubarium_gpu::fine_pose::States {
            flying: of().filter(|a| a.airborne).map(|a| a.id).collect(),
            asleep: of().filter(|a| a.asleep).map(|a| a.id).collect(),
            alert: of().filter(|a| a.alert || r.upright_intents.iter().any(|i| i == a.intent)).map(|a| a.id).collect(),
            hanging: of().filter_map(|a| Some((a.id, f32::from(a.hang_mm?) / 1000.0))).collect(),
            // VEILHOUND-DISPLAY: the sim's meeting display (the driver plays it only for a rig
            // with a display clip); VEILHOUND-CLIPS: the rig's own reading of the call.
            display: of().filter(|a| a.displaying).map(|a| a.id).collect(),
            calling: of().filter(|a| !a.call.is_empty() && r.driver.howl_when().iter().any(|c| c == a.call)).map(|a| a.id).collect(),
            // BELLWING-WALL: perched on a wall's face.
            clinging: of().filter_map(|a| Some((a.id, a.cling?))).collect(),
            // SKEWGAZE-GLIDE: drawn heights, for the glide's vertical speed.
            height: mine.iter().filter_map(|m| Some((m.id, *heights.get(&m.id)?))).collect(),
        };
        r.driver.step_states(now, &mine, &states, look);
        // BODY-DRAW: a body of a lineage with several draws its own body's model.
        if let Some(b) = r.body {
            old_model.extend(of().map(|a| (a.id, b.model)));
        }
        if !r.stages.is_empty() {
            old_model.extend(of().filter_map(|a| Some((a.id, a.age_stage(&r.stages)?))));
        }
        let n = r.driver.bones() as u32;
        for a in of() {
            if let Some(mut pose) = r.driver.rows(a.id, look) {
                // RS-DRAW: landed (its landing done, until it begins to take off) it draws the
                // perched chain, its pose carried onto that chain's bind.
                if let Some((model, fix)) = &r.perched
                    && landed(&r.driver, a.id)
                    && fix.len() == pose.len()
                {
                    for (row, f) in pose.iter_mut().zip(fix.iter()) {
                        *row = crate::voxel::fine::compose_rows(row, f);
                    }
                    old_model.insert(a.id, *model);
                }
                crate::voxel::fine::shift_rows(&mut pose, r.offset);
                posed.insert(a.id, (rows.len() as u32, n));
                rows.extend(pose);
            }
        }
    }
    animals.iter().filter_map(|a| {
        let &(_, model) = species.iter().find(|s| s.0 == a.founder)?;
        // BODY-DRAW: a body of a lineage with several whose own body's rig did not load keeps
        // its figure.
        if rigged.iter().any(|r| r.founder == a.founder && r.body.is_some()) && !rigged.iter().any(|r| r.takes(a.id, a.founder)) {
            return None;
        }
        Some((a.id, old_model.get(&a.id).copied().unwrap_or(model), posed.get(&a.id).copied()))
    }).collect()
}

/// RS-DRAW: whether body `id` has landed in `driver` (at rest with its landing run to its end,
/// in the landed loop or holding the landing's last pose), so it draws a perched chain.
fn landed(driver: &cubarium_gpu::fine_pose::PoseDriver, id: u64) -> bool {
    driver.showing(id).is_some_and(|s| s.act == cubarium_gpu::fine_pose::Act::Rest && s.lead.is_some_and(|l| l >= 1.0))
}

/// SHREDDER-APP: a rigged species in the fine scene and its poses (its model is its
/// `fine_species` entry's).
/// DRONE-THIRD: the drone's model in the fine scene, its rig's clips and its face's rows.
struct FineDrone {
    model: usize,
    rig: cubarium_gpu::frig::Rig,
    face: crate::voxel::drone::Face,
}

/// DRONE-THIRD: where the drone is drawn: its middle (world voxels) and the way it faces (yaw,
/// degrees, as the camera's: from +z toward +x), upright and level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DroneDraw {
    pub pos: [f32; 3],
    pub yaw_deg: f32,
}

/// DRONE-THIRD: the drone's instance key (apart from the animals' ids, the plants' `1 << 63`
/// and the buildings' `1 << 62`).
const DRONE_KEY: u64 = (3 << 62) | 0xd20e;
/// DRONE-THIRD: the drone's hover bob: up and down by this much, world voxels (3 cm), once
/// every this many seconds.
const DRONE_BOB_VOXELS: f32 = 0.24;
const DRONE_BOB_S: f64 = 2.6;

struct FineRigged {
    founder: cubarium_voxel_fauna::Founder,
    /// Its chain's shift from the rig's frame (`render.fine.rigs.<lineage>.offset`).
    offset: [f32; 3],
    driver: cubarium_gpu::fine_pose::PoseDriver,
    /// BELLWING-LOOK: its model's colour rows, when its folder has them.
    tints: Option<cubarium_gpu::fine_tint::Tints>,
    /// VEILHOUND-FINE, VH-AGES: its age stages' models (the same skeleton, posed by the same
    /// driver), in order, each with the share of a body's whole lifespan from which it draws it.
    stages: Vec<(usize, f64)>,
    /// VEILHOUND-FINE: the held intents that read as alert (`upright_intents`).
    upright_intents: Vec<String>,
    /// RS-DRAW: its landed bodies' model (a second rig bound in the landed pose) and the rows
    /// that carry the driver's poses onto it ([`crate::voxel::fine::Perched`]).
    perched: Option<(usize, Arc<Vec<cubarium_gpu::frig::Rows>>)>,
    /// BODY-DRAW: which of its lineage's bodies it is, when the lineage has several: it poses
    /// and draws only the bodies [`crate::voxel::fine::stand_in`] gives it, with its own model.
    /// `None`: every body of its lineage.
    body: Option<FineBody>,
}

/// BODY-DRAW: one of a lineage's bodies ([`FineRigged::body`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FineBody {
    /// Its place among them (the entry's `dir` 0, its `bodies` 1 on), and how many there are.
    index: u32,
    count: u32,
    /// Its chain in the scene's models.
    model: usize,
}

impl FineRigged {
    /// BODY-DRAW: whether body `id` of lineage `founder` is posed and drawn by this rig: its
    /// lineage's, and when the lineage has several bodies, the one the stand-in gives it.
    fn takes(&self, id: u64, founder: cubarium_voxel_fauna::Founder) -> bool {
        body_takes(self.founder, self.body, id, founder)
    }
}

/// [`FineRigged::takes`] of a rig of lineage `mine` and body `body`.
fn body_takes(mine: cubarium_voxel_fauna::Founder, body: Option<FineBody>, id: u64, founder: cubarium_voxel_fauna::Founder) -> bool {
    founder == mine && body.is_none_or(|b| crate::voxel::fine::stand_in(id, b.count, 1).0 == b.index)
}

/// BELLWING-LOOK: each of `animals` of a tinted rig's species, its palette offset: the row of
/// its own pigment, or of `pigment_override` (captures) when one is given. Others draw row 0.
fn fine_tints(rigged: &[FineRigged], animals: &[FineAnimal], pigment_override: Option<[f32; 2]>) -> rustc_hash::FxHashMap<u64, u32> {
    let mut out = rustc_hash::FxHashMap::default();
    for r in rigged {
        let Some(t) = r.tints else { continue };
        for a in animals.iter().filter(|a| r.takes(a.id, a.founder)) {
            // BODY-DRAW: one of several bodies is drawn in the skin tone the stand-in gives it
            // (its `skin.json`'s tones: row `tone`, of the amounts `tone / steps` and none).
            let own = match r.body {
                Some(b) => {
                    let tone = crate::voxel::fine::stand_in(a.id, b.count, t.steps + 1).1;
                    [tone as f32 / t.steps.max(1) as f32, 0.0]
                }
                None => a.pigment.map(|p| f32::from(p) / 255.0),
            };
            out.insert(a.id, t.offset(pigment_override.unwrap_or(own)));
        }
    }
    out
}

impl Packer {
    /// `tiles`: the vine tile atlas is loaded, so the latticevine is drawn as the tile
    /// layer; otherwise it is plain voxel cells in the stands' grid.
    fn new(
        p: &VoxelParams,
        models: Option<Arc<ModelLibrary>>,
        tiles: bool,
        species: SpeciesFaces,
        emission: Emission,
    ) -> Packer {
        let mut glyphs = vec![0u8; p.glyph_bytes()];
        let used = appearance::atlas_len(p.s, p.rise);
        debug_assert!(used <= glyphs.len());
        debug_assert!(appearance::ATLAS_GLYPHS <= MAX_GLYPHS);
        appearance::write_atlas(p.s, p.rise, &mut glyphs[..used]);
        let mut stands = Stands::empty(p.width, p.height, p.depth);
        stands.set_vine_cells(!tiles);
        stands.set_incremental(true);
        // The lit tier divides a stand's own shade out of its own cells; the free camera's
        // pick names the stand under the cursor from them (PICK-STAND), on every tier. Off
        // the lit tier and the plant pass no draw reads them, so the picture is unchanged.
        stands.track_owners();
        if p.lit {
            stands.set_emission(emission.on);
        }
        let mut animals = Animals::empty(p.width, p.height, p.depth);
        animals.set_emission(p.lit && emission.on);
        let n = p.voxel_count();
        Packer {
            effects: Default::default(),
            stands,
            vine_tiles: tiles,
            core_vines: false,
            candle: (p.lit && emission.on && emission.candle.on()).then_some(emission.candle),
            candle_class: Vec::new(),
            incremental: true,
            plants: None,
            ease: (p.lit && emission.on).then(|| GlowEase::new(emission.ease)),
            ease_holds: Default::default(),
            ease_dirty: Vec::new(),
            ease_vine_holds: Vec::new(),
            ease_targets: Vec::new(),
            ease_fill: Default::default(),
            style_fades: StyleFades::new(emission.colour_fade_s),
            vine_fades: VineFades::new(emission.colour_fade_s),
            fade_now: 0.0,
            #[cfg(test)]
            style_room_cap: None,
            switched: Vec::new(),
            vine_restarted: Vec::new(),
            animals,
            models,
            figures: false,
            published_poses: false,
            figure_models: FigureModels::default(),
            figure_specs: Vec::new(),
            fine_animals: Vec::new(),
            vine_source: None,
            fine_bloomcrowns: Vec::new(),
            fed_plants: None,
            cover_faces: None,
            figure_cells: Default::default(),
            figure_emitters: Vec::new(),
            specimens: Vec::new(),
            palette: Palette::new(),
            species,
            plant_keys: Vec::new(),
            animal_keys: Vec::new(),
            keys_tick: 0,
            style_overflow: 0,
            roof: vec![0; n],
            roof_materials: Vec::new(),
            roof_snapshot: None,
            #[cfg(test)]
            terrain_compares: 0,
            roof_version: None,
            roof_world: None,
            terrain_patch: true,
            stand_patch: true,
            tops_patch: None,
            last_terrain: TerrainPack::default(),
            core_terrain: CoreTerrain::Nothing,
            core_shape: CoreShape::Nothing,
            roof_key: 0,
            plane_notes: Vec::new(),
            glyphs,
            overlay: Vec::new(),
            vines: Vec::new(),
            vines_raw: Vec::new(),
            vine_at: Default::default(),
            vine_key: None,
            vines_moved: false,
            cover_override: None,
            wet: false,
            fresh_sky: false,
            light: p.lit.then(|| LightPlanes {
                sky: vec![255; n],
                sky_key: 0,
                submitted: 0,
                current: false,
                bake: true,
                worker: SkyWorker::spawn(),
                canopy: Canopy::new(p.width, p.depth).wrapping_z(p.wrap_z),
                canopy_plane: vec![0; p.canopy_bytes()],
                canopy_key: 0,
                glow: Glow::new(p.width, p.height, p.depth).wrapping_z(p.wrap_z),
                glow_set: GlowSet::new(p.width, p.height, p.depth).wrapping_z(p.wrap_z),
                emission,
                emitters: Vec::new(),
                stand_emitters: Vec::new(),
                stand_emitter_cells: Default::default(),
                animal_emitters: Vec::new(),
                vine_emitters: Vec::new(),
            }),
            delta: Delta {
                master: vec![VoxelTexel::default(); n],
                keyed: vec![0; n.div_ceil(64)],
                dirty_bits: vec![0; n.div_ceil(64)],
                full: true,
                ..Delta::default()
            },
            stands_from_nothing: false,
        }
    }

    /// What the sink's packer takes from `cfg` beside [`Packer::new`]: the effects, the
    /// animals' draw settings, figures, the foliage fade and the plant pass. The oracle's
    /// packers take it too (RB-PACK), so they pack as the app packs.
    fn configure(&mut self, cfg: &VoxelConfig, params: &VoxelParams) {
        self.effects = crate::voxel::effects::Effects::new(cfg.particles.clone(), cfg.light.emit_fade_s);
        self.animals.set_hunker_s(cfg.hunker_s);
        self.animals.set_idle_actions(cfg.figures.idle.clone());
        self.animals.set_meal_flash(cfg.meal_flash);
        self.animals.set_condition_fade_s(cfg.light.colour_fade_s);
        self.animals.set_remains_look(cfg.render.remains);
        self.figures = cfg.figures.animals == AnimalDraw::Models;
        self.figure_models.set_rig_drawn(cfg.figures.rig != RigDraw::Off);
        self.stands.set_foliage_fade_s(cfg.foliage_fade_s);
        self.stands.set_plant_turn(cfg.plants.turn);
        if cfg.figures.plants == PlantDraw::Models {
            // The stamp switches foliage states at once; the plant pass grows the change in
            // over `foliage_fade_s` instead of the stamp's cell-by-cell swap.
            self.stands.set_foliage_fade_s(0.0);
            if !params.lit {
                self.stands.track_owners();
            }
            self.plants = Some(plants::PlantTracker::new(
                cfg.plants.clone(),
                cfg.foliage_fade_s,
                params.width,
                params.height,
                params.depth,
            ));
        }
    }

    /// This packer packs every tick in full: the oracle.
    /// The terrain changes packed since the free camera's core last took them.
    fn take_core_terrain(&mut self) -> CoreTerrain {
        std::mem::take(&mut self.core_terrain)
    }

    /// Where mesh classes changed since the free camera's core last took them.
    fn take_core_shape(&mut self) -> CoreShape {
        std::mem::take(&mut self.core_shape)
    }

    fn full_only(mut self) -> Packer {
        self.incremental = false;
        // RB-PACK: the stands from nothing every pack, by the change-only rebuild's own
        // rebuild from nothing (`stand_delta`: what the full rebuild places, one style per
        // thing drawn). The full rebuild takes a style per stamp and stops drawing once a
        // wide world's run past the cap (65 535): on World 5 its seed marks went missing.
        self.stands_from_nothing = true;
        self
    }

    /// Ease the film marks on this clock instead of the wall clock (`None`: the wall
    /// clock), so two packers fed the same ticks draw the same film.
    fn set_film_now(&mut self, now: Option<Instant>) {
        self.stands.set_film_now(now);
    }

    /// The packed texels, texture order: what the images hold once every owed brick is up.
    fn master(&self) -> &[VoxelTexel] {
        &self.delta.master
    }

    /// Texel `i` of [`Packer::master`] as the shader resolves it.
    fn resolved(&self, i: usize) -> Resolved {
        let t = self.delta.master[i];
        let bytes = [t.0[0], t.0[1], t.0[2]];
        match self.delta.is_keyed(i).then(|| self.palette.key(t.style())).flatten() {
            Some(k) => Resolved::Styled(bytes, palette::voxel_style(k), palette::curve_of(k)),
            None => Resolved::Raw(t.0),
        }
    }

    /// The style table and emission curves as the GPU should hold them.
    fn style_table(&self, styles: &mut [VoxelStyle], curves: &mut [u8; MAX_STYLES]) {
        self.palette.write(styles, curves);
    }

    /// Fill every free slot with a style of its own (tests: an overflow).
    #[cfg(test)]
    fn fill_palette(&mut self) -> Vec<u8> {
        let mut held = Vec::new();
        for n in 0.. {
            let c = [1e-3 * n as f32, 0.123, 0.456];
            let key = (crate::voxel::stand::Style { wood: c, crown: c, heart: c }, 0, [None; 2], None);
            match self.palette.acquire(&key) {
                Some(s) => held.push(s),
                None => break,
            }
        }
        held
    }

    /// Give back what [`Packer::fill_palette`] took.
    #[cfg(test)]
    fn empty_palette(&mut self, held: Vec<u8>) {
        for s in held {
            self.palette.release(s);
        }
    }

    /// Styles given a slot since the packer was made.
    fn styles_made(&self) -> u64 {
        self.palette.made()
    }

    /// The planes as this packer holds them: roof, glyphs, sky, canopy, glow (the last
    /// three empty in the flat tier).
    fn planes(&self) -> (&[u8], &[u8], &[u8], &[u8], &[u8]) {
        match &self.light {
            Some(l) => (
                &self.roof,
                &self.glyphs,
                &l.sky,
                &l.canopy_plane,
                if self.incremental { &l.glow_set.bytes } else { &l.glow.bytes },
            ),
            None => (&self.roof, &self.glyphs, &[], &[], &[]),
        }
    }

    /// Whether the lit tier's sky plane is still being computed for the terrain last
    /// packed. Always false in the flat tier.
    fn light_pending(&self) -> bool {
        self.light.as_ref().is_some_and(|l| !l.current)
    }

    /// **RENDER-FEED: the sky is the GPU world's** (RF-SWITCH): no plane is baked or read back
    /// here (the hosted `SkyWorker` goes), and the light is never waited for. The sky plane in
    /// packets stays the open sky, which the renderer no longer uploads.
    pub(super) fn feed_sky(&mut self) {
        if let Some(l) = self.light.as_mut() {
            l.bake = false;
            l.current = true;
            l.worker = SkyWorker::none();
        }
    }

    /// P-32: wait up to `timeout` for the sky plane being computed, without packing ([`VoxelGpuSink::wait_sky`]
    /// for a bare packer): true once it has finished (the next pack takes it in) or when none is awaited.
    fn wait_sky(&mut self, timeout: Duration) -> bool {
        match self.light.as_mut() {
            Some(l) if !l.current => l.worker.wait(timeout),
            _ => true,
        }
    }

    /// Everything that is not a write into the staging buffer: the plant and animal
    /// grids, the roof if the terrain moved, and in the lit tier the canopy, the terrain
    /// handed to the sky's thread if it moved, the sky plane if one has arrived, and the
    /// glow. Returns the slow planes' keys. `candle_s` is the presenter's clock, seconds:
    /// the glowcaps' light is built at their candles' brightness then.
    fn prepare(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
        candle_s: f64,
    ) -> [u64; SLOW_PLANES] {
        self.prepare_with(view, flora, fauna, candle_s, Hint::default())
    }

    fn prepare_with(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
        candle_s: f64,
        hint: Hint<'_>,
    ) -> [u64; SLOW_PLANES] {
        // GLOW-EASE round 2: this pack's time on the presenter's clock.
        self.fade_now = candle_s;
        self.switched.clear();
        // Round 3: the slots the swaps' blends may take this pack (`StyleFades`).
        let free = MAX_STYLES.saturating_sub(self.palette.live() + STYLE_FADE_ROOM);
        #[cfg(test)]
        let free = self.style_room_cap.map_or(free, |cap| free.min(cap));
        self.style_fades.begin(candle_s, free);
        self.vine_fades.begin(candle_s);
        let restarted = &mut self.vine_restarted;
        restarted.clear();
        self.vine_fades.retire(candle_s, |c| restarted.push(c));
        // The terrain first: detect a change before trying the patch or full path below.
        let same_snapshot = hint.terrain.zip(self.roof_snapshot.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
        let terrain_moved = self.roof_version != Some(view.terrain_version)
            || (!same_snapshot && {
                #[cfg(test)]
                { self.terrain_compares += 1; }
                material_bytes(&self.roof_materials) != material_bytes(view.material)
            });
        self.roof_snapshot = hint.terrain.cloned();
        self.last_terrain = TerrainPack::default();
        self.tops_patch = None;
        // DIG-PATH: a terrain the change record lists the edits of is patched where it moved;
        // anything else (another world, no list, too large a list) packs in full.
        let world = hint.world.or_else(|| view.terrain_cache_key().map(|k| k.0));
        self.effects.observe(view, flora, fauna, world);
        let terrain_at = Instant::now();
        let patched = terrain_moved && {
            let p = self.patch_terrain(view, hint, world);
            if let Some((bricks, cells)) = p {
                self.last_terrain = TerrainPack { moved: true, patched: true, bricks, cells, ms: 0.0 };
            }
            p.is_some()
        };
        if terrain_moved && !patched {
            self.last_terrain = TerrainPack { moved: true, ..TerrainPack::default() };
            self.core_terrain = CoreTerrain::Whole;
            let c = view.config;
            roof_table(view.material, c.width, c.height, c.depth, &mut self.roof);
            self.roof_materials.clear();
            self.roof_materials.extend_from_slice(view.material);
            self.roof_version = Some(view.terrain_version);
            self.roof_key += 1;
            self.delta.full = true;
            self.stands.reset_incremental();
            if let Some(l) = &mut self.light
                && l.bake
            {
                l.submitted += 1;
                l.current = false;
                l.worker.submit(l.submitted, view.config, view.material);
            }
            if let Some(l) = &mut self.light {
                l.glow.set_terrain(view.config, view.material);
                l.glow_set.set_terrain(view.config, view.material);
            }
        }
        if terrain_moved {
            self.roof_world = world;
            self.last_terrain.ms = terrain_at.elapsed().as_secs_f64() * 1e3;
        }
        lap!("terrain");
        if self.stands_from_nothing {
            self.stands.reset_incremental();
        }
        let stamped_fauna = (!self.published_poses).then_some(fauna);
        match self.models.as_deref() {
            Some(lib) => {
                self.stands.rebuild_with(view, flora, lib);
                lap!("stands");
                // RB-PACK-2: the stand styles held, against the strip's 65,535 cap.
                count!("#stand styles", self.stands.style_count());
                if self.figures && !self.published_poses {
                    self.animals.rebuild_without_living(view, fauna);
                } else {
                    self.animals.rebuild_with(view, stamped_fauna, lib);
                }
                self.animals.stamp_specimens(view, lib, &self.specimens);
            }
            None => {
                self.stands.rebuild(view, flora);
                if self.figures && !self.published_poses {
                    self.animals.rebuild_without_living(view, fauna);
                } else {
                    self.animals.rebuild(view, stamped_fauna);
                }
            }
        }
        // REMAINS-MODEL: dead bodies are figures where animals are (below, or the pose
        // worker's), and stamped only where animals are stamped.
        if !self.figures {
            self.animals.stamp_remains(view, &fauna, self.models.as_deref());
        }
        lap!("animals");
        if let Some(t) = &mut self.plants {
            // The full pack gathers every plant cell every pack.
            t.set_whole(!self.incremental);
            let delta = &self.delta;
            t.detect(view, flora, &self.stands, &delta.master, |i| delta.is_keyed(i), &mut self.palette, view.tick, candle_s);
            lap!("plant changes");
        }
        fine_bloomcrowns(flora, &mut self.fine_bloomcrowns);
        if self.figures && !self.published_poses {
            fine_animals(fauna, self.models.as_deref(), &mut self.fine_animals);
            figure::specs(&self.animals, view, fauna, self.models.as_deref(), &self.figure_cells, &mut self.figure_models, &mut self.figure_specs);
            let look = self.animals.remains_look();
            figure::remains_specs(&fauna, self.models.as_deref(), view.config.voxel_m, &look, self.animals.emission_on(), &mut self.figure_models, &mut self.figure_specs);
            self.figure_emitters.clear();
            if self.light.as_ref().is_some_and(|l| l.emission.on) {
                let c = view.config;
                self.figure_emitters =
                    figure::emitters_in(&self.figure_models, &self.figure_specs, c.width, c.height, c.depth, c.wrap().wrap_z);
            }
            lap!("figures");
        }
        self.candle_class.clear();
        if let Some(c) = self.candle {
            self.candle_class.extend(flora.stands.iter().map(|s| {
                if s.species == cubarium_voxel_flora::Species::Glowcap {
                    c.class_of(s.id)
                } else {
                    0
                }
            }));
        }
        self.vines_moved = false;
        if self.vine_tiles {
            let root = |id| flora.cover.vine(id).map(|v| v.root);
            let key = match &self.cover_override {
                Some(d) => crate::voxel::stand::vine_key(d.iter().copied(), root),
                None => crate::voxel::stand::vine_key(flora.cover.face_draws(), root),
            };
            if !self.incremental || self.vine_key != Some(key) {
                let draws = match &self.cover_override {
                    Some(d) => d.clone(),
                    None => flora.cover.draw(),
                };
                self.vines_raw = vine::cells(&draws, view.config, root);
                self.vine_key = Some(key);
                self.vines_moved = true;
            }
        }
        lap!("vines");
        if self.ease.is_some() {
            self.ease_step(view, flora, candle_s);
            lap!("glow ease");
        } else if self.vines_moved {
            self.vines.clone_from(&self.vines_raw);
        }
        let mut keys = [0; SLOW_PLANES];
        let incremental = self.incremental && !self.delta.full;
        if let Some(l) = &mut self.light {
            // The sky keeps the plane it has until the one for this terrain arrives: a
            // tick or two of the last terrain's sky after an edit, never a blank one.
            if let Some((id, plane)) = l.worker.poll()
                && id == l.submitted
            {
                self.fresh_sky |= l.sky_key == 0;
                // SKY-PLANES: the slabs, rows and columns the new plane moved, for the uploads.
                let (w, h) = (view.config.width, view.config.height);
                if l.sky.len() == plane.len() {
                    let boxes = cubarium_gpu::voxel::PlaneBox::diff(w, h, &l.sky, &plane);
                    self.plane_notes.push((PLANE_SKY, l.sky_key, l.sky_key + 1, boxes));
                }
                l.sky = plane;
                l.sky_key += 1;
                l.current = true;
            }
            keys[PLANE_SKY] = l.sky_key;
            let stands = &self.stands;
            let crowns = |x, z| stands.crowns_in_column(x, z);
            self.delta.canopy_cols.clear();
            if self.incremental {
                // RB-PACK: the stands whose values held keep their discs; the key moves when a
                // byte of the plane did.
                let moved = l.canopy.update(flora, &mut l.canopy_plane, stands.unchanged()).to_vec();
                let wrote = l.canopy.wrote();
                // Columns whose crown count may have moved: those under a dirty stand cell.
                let (w, h) = (view.config.width as usize, view.config.height as usize);
                let mut cols = moved;
                cols.extend(stands.dirty().iter().map(|&i| (i as usize / h) as u32));
                if !incremental {
                    cols.clear();
                    cols.extend(0..(w * view.config.depth as usize) as u32);
                }
                cols.sort_unstable();
                cols.dedup();
                l.canopy.recount(cols.iter().copied(), crowns);
                if wrote {
                    l.canopy_key += 1;
                }
                self.delta.canopy_cols = cols;
            } else {
                l.canopy.build(flora, &mut l.canopy_plane);
                l.canopy.count_crowns(
                    stands
                        .cells()
                        .filter(|&(x, y, z)| {
                            matches!(stands.at(i64::from(x), i64::from(y), z), Part::Crown { .. })
                        })
                        .map(|(x, _, z)| (x, z)),
                );
                l.canopy_key += 1;
            }
            keys[PLANE_CANOPY] = l.canopy_key;
            lap!("canopy");
            if l.emission.on {
                // A glowcap's lip lights its cave at its candle's brightness this tick.
                let gains = candle_gains(self.candle, candle_s);
                if self.incremental {
                    keys[PLANE_GLOW] = Packer::glow_delta(
                        l,
                        stands,
                        &self.animals,
                        &self.figure_emitters,
                        &self.vines,
                        &self.candle_class,
                        incremental,
                        self.vines_moved,
                        &gains,
                        self.ease.as_ref().map(|e| (e, candle_s, view.config.width, view.config.height)),
                    );
                } else {
                    // The emitters: every stamped cell whose style emits, and the tile
                    // layer's flowering vine cells. A cell an animal stands in still
                    // counts: the glow volume is coarse.
                    l.emitters.clear();
                    let class = &self.candle_class;
                    match &self.ease {
                        // GLOW-EASE: every plant and vine emitter at its ramp this tick.
                        Some(e) => {
                            let (w, h) = (view.config.width, view.config.height);
                            e.each(candle_s, |cell, rgb, _| l.emitters.push((cell_xyz(cell, w, h), rgb)));
                        }
                        None => l.emitters.extend(stands.cells().filter_map(|(x, y, z)| {
                            let rgb = stands.emission(stands.at(i64::from(x), i64::from(y), z))?;
                            let c = stands
                                .owner(i64::from(x), y, z)
                                .and_then(|o| class.get(o).copied())
                                .unwrap_or(0);
                            Some(((x, y, z), rgb.map(|k| k * gains[usize::from(c)])))
                        })),
                    }
                    let animals = &self.animals;
                    l.emitters.extend(animals.cells().filter_map(|(x, y, z)| {
                        let rgb = animals.emission(animals.at(i64::from(x), i64::from(y), z))?;
                        Some(((x, y, z), rgb))
                    }));
                    l.emitters.extend_from_slice(&self.figure_emitters);
                    if self.ease.is_none() {
                        for c in self.vines.iter().filter(|c| c.kind.tiled()) {
                            if let Some(rgb) = colours::vine_emission(c.accent) {
                                l.emitters.push(((c.x, c.y, c.z), srgb_linear(rgb)));
                            }
                        }
                    }
                    l.glow.build(l.emitters.iter().copied(), l.emission.glow, l.emission.reach);
                    keys[PLANE_GLOW] = l.glow.key;
                }
            } else {
                keys[PLANE_GLOW] = if self.incremental { l.glow_set.key } else { l.glow.key };
            }
        }
        lap!("glow");
        keys[PLANE_ROOF] = self.roof_key;
        keys[PLANE_GLYPHS] = GLYPHS_KEY;
        keys[PLANE_STYLES] = 0;
        keys
    }

    /// The change-only pack's glow: the emitter lists rebuilt only from a source that
    /// moved (the stands' when any stand cell is dirty, the vine's when its cells were
    /// rebuilt, the animals' every tick, being few), the grids spread only where their
    /// emitters moved, and the curves mixed at this tick's gains. Returns the glow key.
    #[allow(clippy::too_many_arguments)]
    fn glow_delta(
        l: &mut LightPlanes,
        stands: &Stands,
        animals: &Animals,
        figures: &[((u32, u32, u32), [f32; 3])],
        vines: &[VineCell],
        class: &[u8],
        incremental: bool,
        vines_moved: bool,
        gains: &[f32],
        ease: Option<(&GlowEase, f64, u32, u32)>,
    ) -> u64 {
        // GLOW-EASE: the plants' and the vine's emitters are its instances, mixed in at
        // their ramps every tick; the grids hold the animals' and figures' alone.
        if let Some((e, now, w, h)) = ease {
            let beasts: Vec<_> = animals
                .cells()
                .filter_map(|(x, y, z)| {
                    let rgb = animals.emission(animals.at(i64::from(x), i64::from(y), z))?;
                    Some(((x, y, z), 0u8, rgb))
                })
                .chain(figures.iter().map(|&(v, rgb)| (v, 0u8, rgb)))
                .collect();
            if !incremental || beasts != l.animal_emitters || !l.stand_emitters.is_empty() || !l.vine_emitters.is_empty() {
                l.stand_emitters.clear();
                l.stand_emitter_cells.clear();
                l.vine_emitters.clear();
                l.animal_emitters = beasts;
                l.glow_set.update(l.animal_emitters.iter().copied(), l.emission.glow, l.emission.reach);
            }
            lap!("glow emitters");
            l.emitters.clear();
            e.each(now, |cell, rgb, _| l.emitters.push((cell_xyz(cell, w, h), rgb)));
            l.emitters.extend(l.animal_emitters.iter().map(|&(v, _, rgb)| (v, rgb)));
            let n = l.emitters.len() - l.animal_emitters.len();
            l.glow_set.mix_with(gains, l.emitters[..n].iter().copied(), l.emission.glow, l.emission.reach);
            lap!("glow mix");
            return l.glow_set.key;
        }
        // A dirty stand cell moves the emitters only if it emits now or did.
        let moved = !incremental
            || stands.dirty().iter().any(|&g| {
                l.stand_emitter_cells.contains(&g) || stands.emission(stands.at_index(g)).is_some()
            });
        if moved {
            l.stand_emitters.clear();
            l.stand_emitter_cells.clear();
            for g in stands.stamped() {
                let Some(rgb) = stands.emission(stands.at_index(g)) else { continue };
                let (x, y, z) = stands.xyz(g);
                let c = stands
                    .owner(i64::from(x), y, z)
                    .and_then(|o| class.get(o).copied())
                    .unwrap_or(0);
                l.stand_emitters.push(((x, y, z), c, rgb));
                l.stand_emitter_cells.insert(g);
            }
        }
        if !incremental || vines_moved {
            l.vine_emitters.clear();
            for c in vines.iter().filter(|c| c.kind.tiled()) {
                if let Some(rgb) = colours::vine_emission(c.accent) {
                    l.vine_emitters.push(((c.x, c.y, c.z), 0, srgb_linear(rgb)));
                }
            }
        }
        let beasts: Vec<_> = animals
            .cells()
            .filter_map(|(x, y, z)| {
                let rgb = animals.emission(animals.at(i64::from(x), i64::from(y), z))?;
                Some(((x, y, z), 0u8, rgb))
            })
            .chain(figures.iter().map(|&(v, rgb)| (v, 0u8, rgb)))
            .collect();
        // The grids see the emitters again only when some source moved.
        if moved || !incremental || vines_moved || beasts != l.animal_emitters {
            l.animal_emitters = beasts;
            let all: Vec<_> = l
                .stand_emitters
                .iter()
                .chain(&l.animal_emitters)
                .chain(&l.vine_emitters)
                .copied()
                .collect();
            l.emitters.clear();
            l.emitters.extend(all.iter().map(|&(v, _, rgb)| (v, rgb)));
            l.glow_set.update(all.into_iter(), l.emission.glow, l.emission.reach);
        }
        lap!("glow emitters");
        l.glow_set.mix_with(gains, std::iter::empty(), 0.0, 0);
        lap!("glow mix");
        l.glow_set.key
    }

    /// GLOW-EASE's tick (`crate::voxel::glow_ease`): this tick's targets from the stands'
    /// emitting cells and the vine's open flowers (each flower at its nectar fill), the
    /// ramps moved to them at `now`, what the cells let go of still draw ([`Hold`]), and
    /// the vines put together again with the held flowers when those moved.
    fn ease_step(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64) {
        let Some(mut ease) = self.ease.take() else { return };
        let c = view.config;
        let (w, h) = (c.width, c.height);
        // Each open flower's nectar fill, by the air cell its tile is drawn in: its nectar
        // over what a latticevine flower opens with (`VineConfig::nectar_per_flower`), so a
        // full flower glows full. Not the animals' `scent.nectar_full`: that is a full
        // bloomcrown's stock, some 70 times a vine flower's, and drew every flower at ~1.5 %.
        self.ease_fill.clear();
        if ease.ease.nectar {
            let full = flora.config.latticevine.nectar_per_flower();
            for f in flora.cover.flowers() {
                let (ox, oy, oz) = f.face.dir.offset();
                let y = i64::from(f.face.y) + oy;
                // WRAP-RENDER: z wraps on a torus (`Wrap::z`), ends on a ring.
                let Some(z) = c.wrap().z(i64::from(f.face.z) + oz) else { continue };
                if y < 0 || y >= i64::from(h) {
                    continue;
                }
                let x = (i64::from(f.face.x) + ox).rem_euclid(i64::from(w)) as u32;
                let cell = VoxelStaging::index(w, h, x, y as u32, z) as u32;
                let fill = if full > 0.0 { (f.nectar / full).clamp(0.0, 1.0) } else { 1.0 };
                let e = self.ease_fill.entry(cell).or_insert(0.0);
                *e = e.max(fill);
            }
        }
        let fill = |cell: u32| self.ease_fill.get(&cell).copied().unwrap_or(0.0);
        let targets = &mut self.ease_targets;
        targets.clear();
        let stands = &self.stands;
        for g in stands.stamped() {
            let part = stands.at_index(g);
            let Some(rgb) = stands.emission(part) else { continue };
            let (x, y, z) = stands.xyz(g);
            let cell = VoxelStaging::index(w, h, x, y, z) as u32;
            let seed = glow_ease::cell_seed(cell);
            let owner = stands.owner(i64::from(x), y, z).and_then(|o| flora.stands.get(o));
            let (kind, seed, level) = match owner.map(|s| (s.species, s.id)) {
                Some((cubarium_voxel_flora::Species::Lanternberry, _)) => (EaseKind::Lantern, seed, 1.0),
                Some((cubarium_voxel_flora::Species::Glowcap, id)) => (EaseKind::Lip, id, 1.0),
                Some(_) => (EaseKind::Steady, seed, 1.0),
                // An emitting cell no stand owns is a plain-cell vine flower.
                None => (EaseKind::Flower, seed, ease.ease.flower_level(fill(cell))),
            };
            targets.push(EaseTarget { cell, rgb, level, kind, seed });
        }
        let mouth = srgb_linear(colours::BELL_MOUTH);
        for v in self.vines_raw.iter().filter(|v| v.kind.tiled() && v.accent.emissive()) {
            let cell = VoxelStaging::index(w, h, v.x, v.y, v.z) as u32;
            let level = ease.ease.flower_level(fill(cell));
            targets.push(EaseTarget { cell, rgb: mouth, level, kind: EaseKind::Flower, seed: glow_ease::cell_seed(cell) });
        }
        ease.update(now, targets.iter().copied());
        // What each cell let go of drew, so it has something to fade on.
        for &cell in ease.released() {
            let (x, y, z) = cell_xyz(cell, w, h);
            let i = cell as usize;
            let hold = if appearance::plant_class(stands.at(i64::from(x), i64::from(y), z)) != PART_NONE {
                Some(Hold::Glyph)
            } else if let Some(v) = self.vine_at.get(&cell) {
                Some(Hold::Vine(*v))
            } else {
                let t = self.delta.master[i];
                let key = self.delta.is_keyed(i).then(|| self.palette.key(t.style()).copied()).flatten();
                (t.material() == 0 && t.part() != PART_NONE && t.part() != PART_ANIMAL_INTERIM)
                    .then_some(Hold::Ghost(t, key))
            };
            if let Some(hold) = hold {
                self.ease_holds.insert(cell, hold);
                self.ease_dirty.push(cell);
            }
        }
        // A hold ends when its cell has ramped out, or is lit again.
        let dirty = &mut self.ease_dirty;
        self.ease_holds.retain(|&cell, _| {
            let keep = ease.holds(cell);
            if !keep {
                dirty.push(cell);
            }
            keep
        });
        // The vines with the held flowers back in, when either moved.
        let mut held: Vec<VineCell> = self
            .ease_holds
            .values()
            .filter_map(|h| match h {
                Hold::Vine(v) => Some(*v),
                _ => None,
            })
            .collect();
        held.sort_unstable_by_key(|v| (v.z, v.y, v.x));
        if self.vines_moved || held != self.ease_vine_holds {
            self.vines.clone_from(&self.vines_raw);
            for v in &held {
                match self.vines.binary_search_by_key(&(v.z, v.y, v.x), |c| (c.z, c.y, c.x)) {
                    Ok(at) => self.vines[at] = *v,
                    Err(at) => self.vines.insert(at, *v),
                }
            }
            self.ease_vine_holds = held;
            self.vines_moved = true;
        }
        self.ease = Some(ease);
    }

    /// GLOW-EASE: every emitting cell's colour and on share at `now`, for the renderer's
    /// emitter table, in cell order.
    fn emit_cells(&self, now: f64, out: &mut Vec<cubarium_gpu::voxel::EmitCell>) {
        out.clear();
        if let Some(e) = &self.ease {
            e.each(now, |cell, rgb, on| out.push(cubarium_gpu::voxel::EmitCell::emitter(cell, rgb, on)));
            out.sort_unstable_by_key(|c| c.cell);
        }
        // GLOW-EASE round 2: each vine cell part way through a tile swap, its old tile and
        // the share of it still shown, with its emission when it has one.
        if !self.vine_fades.is_empty() {
            let emitters = out.len();
            self.vine_fades.each(now, |cell, tile, share| match out[..emitters].binary_search_by_key(&cell, |c| c.cell) {
                Ok(at) => out[at].vine = Some((tile, share)),
                Err(_) => out.push(cubarium_gpu::voxel::EmitCell {
                    vine: Some((tile, share)),
                    ..cubarium_gpu::voxel::EmitCell::none(cell)
                }),
            });
            out.sort_unstable_by_key(|c| c.cell);
        }
        // CELL-SHRINK: each plant cell part way through arriving or leaving, its size (the
        // weight of the light it casts), and the share of its crown neighbours' edges toward
        // it drawn (one less its size).
        if let Some(t) = self.plants.as_ref().filter(|t| t.changing()) {
            // (cell, what: 0 its size, 1 its left edge, 2 its right edge, value)
            let mut adds: Vec<(u32, u8, f32)> = Vec::new();
            t.lights(now, |cell, size, [left, right]| {
                if size < 1.0 {
                    adds.push((cell, 0, size));
                }
                if left != u32::MAX {
                    adds.push((left, 2, 1.0 - size));
                }
                if right != u32::MAX {
                    adds.push((right, 1, 1.0 - size));
                }
            });
            adds.sort_unstable_by_key(|a| a.0);
            let listed = out.len();
            let mut k = 0;
            while k < adds.len() {
                let cell = adds[k].0;
                let found = out[..listed].binary_search_by_key(&cell, |c| c.cell).ok();
                let mut c = found.map_or(cubarium_gpu::voxel::EmitCell::none(cell), |at| out[at]);
                while k < adds.len() && adds[k].0 == cell {
                    let (_, what, v) = adds[k];
                    match what {
                        0 => c.plant = Some(v),
                        1 => c.edge[0] = Some(c.edge[0].map_or(v, |e: f32| e.min(v))),
                        _ => c.edge[1] = Some(c.edge[1].map_or(v, |e: f32| e.min(v))),
                    }
                    k += 1;
                }
                match found {
                    Some(at) => out[at] = c,
                    None => out.push(c),
                }
            }
            out.sort_unstable_by_key(|c| c.cell);
        }
    }

    /// Whether the renderer's emitter table has anything to carry: an eased emitter, a
    /// vine cell part way through a tile swap, or a plant cell arriving or leaving.
    fn emit_table_live(&self) -> bool {
        self.ease.is_some() || !self.vine_fades.is_empty() || self.plants.as_ref().is_some_and(|t| t.changing())
    }

    /// GLOW-EASE round 2: the vines were put together again (`old` the cells they had): a
    /// cell keeping its vine with another tile (density, accent, shape) cross-fades from the
    /// old tile ([`VineFades`]); a cell gaining or losing its vine does not.
    fn vine_switches(&mut self, old: &rustc_hash::FxHashMap<u32, VineCell>, w: u32, h: u32) {
        let now = self.fade_now;
        if self.vine_fades.on() {
            for c in self.vines.iter().filter(|c| c.kind.tiled()) {
                let i = VoxelStaging::index(w, h, c.x, c.y, c.z) as u32;
                match old.get(&i) {
                    Some(o) if o.kind == c.kind => {
                        let ((_, ob, oa), (_, nb, na)) = (o.texel_bytes(), c.texel_bytes());
                        if (ob, oa) != (nb, na) {
                            let flush = c.kind == cubarium_session::view_state::vine::CellKind::Flush;
                            self.switched.push(VoxelStaging::index(w, h, c.x, c.y, c.z + u32::from(flush)) as u32);
                        }
                        self.vine_fades.switch(i, (ob, oa), (nb, na), now);
                    }
                    _ => self.vine_fades.forget(i),
                }
            }
            for &i in old.keys() {
                let (x, y, z) = cell_xyz(i, w, h);
                if self.vines.binary_search_by_key(&(z, y, x), |c| (c.z, c.y, c.x)).is_err() {
                    self.vine_fades.forget(i);
                }
            }
        }
    }

    /// GLOW-EASE round 2: the style key cell `i` drew with last pack, if it drew a plant
    /// with one (what a colour swap starts from).
    fn held_key(&self, i: usize) -> Option<StyleKey> {
        let m = &self.delta.master[i];
        (self.delta.is_keyed(i) && is_plant(m)).then(|| self.palette.key(m.style()).copied()).flatten()
    }

    /// GLOW-EASE round 2: the style key plant cell `i` (texel `t`) draws with this pack:
    /// `key`'s, unless its colours are part way through a swap ([`StyleFades`]), when its
    /// colours are the blend this pack. `held` is what it drew last pack ([`Packer::held_key`]):
    /// a swap from it begins when it differs in colour alone, between keys of the same texture
    /// role and faces by more than a visible step (`colour_fade::close`); one the style
    /// table has no room for waits, the cell keeping what it drew (`StyleFades::draw`).
    fn faded_key(&mut self, i: usize, t: &VoxelTexel, key: Option<StyleKey>, held: Option<StyleKey>) -> Option<StyleKey> {
        if !self.style_fades.on() {
            return key;
        }
        let cell = i as u32;
        let Some(k) = key.filter(|_| is_plant(t)) else {
            self.style_fades.forget(cell);
            return key;
        };
        let held = if self.style_fades.fading(cell) {
            None
        } else {
            held.filter(|hk| hk.1 == k.1 && hk.2 == k.2 && hk.0 != k.0).map(|hk| hk.0)
        };
        let style = self.style_fades.draw(cell, held, k.0, self.fade_now);
        if held.is_some() && self.style_fades.fading(cell) {
            self.switched.push(cell);
        }
        Some((style, k.1, k.2, k.3))
    }

    /// The style key a plant part draws with, resolved once a tick.
    fn plant_key(&mut self, part: Part, owner: Option<usize>) -> Option<StyleKey> {
        let index = usize::from(part.style()?);
        if let Some((tick, key)) = self.plant_keys.get(index)
            && *tick == self.keys_tick
        {
            return Some(*key);
        }
        let stands = &self.stands;
        let style = stands.style(part)?;
        let cell = stands.model_cell(part);
        let faces = cell.map_or([None; 2], |(sp, tag)| self.species.faces(sp, tag));
        let emit = stands.emission(part).map(|e| emit_key(e, stands.emits_whole(part)));
        // The only crown stamp without a stand owner is a plain vine.
        let role = if self.core_vines && owner.is_none() && matches!(part, Part::Crown { .. }) {
            cubarium_gpu::voxel::ROLE_VINE_MARK
        } else {
            role_of(cell.map(|(_, tag)| tag))
        };
        let key = (style, role, faces, emit);
        if self.plant_keys.len() <= index {
            self.plant_keys.resize(index + 1, (0, key));
        }
        self.plant_keys[index] = (self.keys_tick, key);
        Some(key)
    }

    /// The style key an animal part draws with, resolved once a tick.
    fn animal_key(&mut self, beast: AnimalPart) -> Option<StyleKey> {
        let index = usize::from(beast.style()?);
        if let Some((tick, key)) = self.animal_keys.get(index)
            && *tick == self.keys_tick
        {
            return Some(*key);
        }
        let style = self.animals.style(beast)?;
        let emit = self.animals.emission(beast);
        let key = (style, 0, [None; 2], emit.map(|e| emit_key(e, false)));
        if self.animal_keys.len() <= index {
            self.animal_keys.resize(index + 1, (0, key));
        }
        self.animal_keys[index] = (self.keys_tick, key);
        Some(key)
    }

    /// A plant or animal cell's texel over its material and water (texture index `i`), or
    /// `None` where nothing draws over them: the full pack's per-cell rule, shared by the
    /// change-only pack so the two cannot drift.
    fn overlay(&mut self, view: &VoxelView<'_>, i: usize, w: u32, h: u32) -> Option<Composed> {
        let (wu, hu) = (w as usize, h as usize);
        let (x, y, z) = ((i % wu) as u32, ((i / wu) % hu) as u32, (i / (wu * hu)) as u32);
        let du = view.config.depth as usize;
        let src = (y as usize * du + z as usize) * wu + x as usize;
        let m = view.material[src];
        if m.is_solid() {
            return None;
        }
        let xi = i64::from(x);
        let mats = &view.config.materials;
        let beasts = !self.animals.is_empty();
        // The animal after the plant in its own cell, as the CPU presenter stamps it: a
        // body standing in a turf covers the turf.
        let beast = if beasts {
            self.animals.at(xi, i64::from(y), z)
        } else {
            AnimalPart::None
        };
        if let Some(key) = self.animal_key(beast) {
            // An emitting part (lit tier, `colours::animal_emission`) draws the emissive
            // animal glyph in its emissive colour.
            let glyph = match key.3 {
                Some(_) => appearance::animal_emissive_glyph(beast.glyph()),
                None => beast.glyph(),
            };
            let mut t = texel_of(mats, m, view.free[src], view.pore(src), PART_ANIMAL_INTERIM, glyph.0, 0);
            // The sleep pose's class and entry (0: not posing; `voxel::sleep`).
            t.0[2] = self.animals.pose_at(xi, i64::from(y), z);
            return Some((t, Some(key)));
        }
        let p = self.stands.at(xi, i64::from(y), z);
        // Under a settling torso (WX4): a faceless leg cell, over whatever plant is there,
        // so the walk looks for the torso from here. Under a dipping head: a faceless torso
        // cell, where no plant is (`sleep::is_soft_mark`).
        let under = if beasts { self.animals.pose_at(xi, i64::from(y), z) } else { 0 };
        if under != 0 && (!sleep::is_soft_mark(under) || appearance::plant_class(p) == PART_NONE) {
            let mut t = texel_of(mats, m, view.free[src], view.pore(src), PART_ANIMAL_INTERIM, 0, 0);
            t.0[2] = under;
            return Some((t, None));
        }
        let class = appearance::plant_class(p);
        if class == PART_NONE {
            // GLOW-EASE: an emitter eaten or gone draws as it was while it fades.
            if !self.ease_holds.is_empty()
                && let Some(&Hold::Ghost(g, key)) = self.ease_holds.get(&(i as u32))
            {
                let mut t = texel_of(mats, m, view.free[src], view.pore(src), g.part(), g.glyph(), 0);
                t.0[2] = g.0[2];
                return Some((t, key));
            }
            // CELL-SHRINK: a plant cell leaving through the plant pass's grow-in stays in the
            // volume while it shrinks (the walk passes it; the plant pass draws it), so the
            // AO crease and the shadow it casts fade with its size (`world.wgsl`'s
            // `plantSize`). Only in dry air nothing else claims: water would have the walk
            // draw it, and a vine cell takes the air.
            if let Some(t) = &self.plants
                && let Some((g, key)) = t.ghost(i as u32)
                && !self.vine_at.contains_key(&(i as u32))
            {
                let mut t = texel_of(mats, m, view.free[src], view.pore(src), g.part(), g.glyph(), 0);
                t.0[2] = g.0[2];
                return t.dry().then_some((t, key));
            }
            return None;
        }
        let stands = &self.stands;
        // CELL-SHRINK: an edge toward a crown cell still growing in stays drawn, faded by its
        // size (`world.wgsl`'s `crownEdge`), until it has grown.
        let arriving = |dx: u32| {
            self.plants
                .as_ref()
                .is_some_and(|t| t.arriving(VoxelStaging::index(w, h, (x + dx) % w, y, z) as u32))
        };
        let mut glyph = appearance::plant_glyph(
            p,
            !stands.crown_continues(p, xi - 1, y, z) || arriving(w - 1),
            !stands.crown_continues(p, xi + 1, y, z) || arriving(1),
        );
        // An emitting crown or heart cell draws the atlas's emissive variant (only the lit
        // tier with emission gives a style one).
        let emits = stands.emission(p).is_some();
        // GLOW-EASE: a cell ramping out keeps its emitting texels to fade on.
        let held = !emits
            && !self.ease_holds.is_empty()
            && matches!(self.ease_holds.get(&(i as u32)), Some(Hold::Glyph));
        if matches!(p, Part::Crown { .. }) && (emits || held) {
            glyph = appearance::emissive_glyph(glyph);
        }
        // A glowcap's lip takes its candle curve's copy of the style.
        let curve = if emits && !self.candle_class.is_empty() {
            stands
                .owner(xi, y, z)
                .and_then(|o| self.candle_class.get(o).copied())
                .unwrap_or(0)
        } else {
            0
        };
        let owner = stands.owner(xi, y, z);
        let mut key = self.plant_key(p, owner);
        if curve != 0
            && let Some(k) = &mut key
            && let Some(emit) = &mut k.3
        {
            emit[3] = (emit[3] & 1) | u32::from(curve) << 1;
        }
        let mut t = texel_of(mats, m, view.free[src], view.pore(src), class, glyph.0, 0);
        if let Some(l) = &self.light {
            let crown = matches!(p, Part::Crown { .. });
            t.0[2] = l.canopy.plant_byte(owner, crown, x, y, z);
        }
        // A part without a style draws with slot 0, as it always has.
        Some((t, key))
    }

    /// The vine's tile texel over `t`, if the vine has a cell there that nothing else
    /// claimed: an organism, a stand or a ground mark in the same voxel wins.
    #[inline]
    /// `tile`: the tile its texel carries in place of its own while a third tile waits
    /// (`VineFades::drawn`).
    fn with_vine(t: VoxelTexel, c: &VineCell, tile: Option<(u8, u8)>) -> Option<VoxelTexel> {
        // A head's faceless cell gives way to a vine as it does to a plant.
        let soft = t.part() == PART_ANIMAL_INTERIM && t.glyph() == 0 && sleep::is_soft_mark(t.0[2]);
        if t.material() == 0 && (t.part() == PART_NONE || soft) {
            let (glyph, b, a) = c.texel_bytes();
            let (b, a) = tile.unwrap_or((b, a));
            return Some(t.with_vine(glyph, b, a));
        }
        None
    }

    /// The slot a composed texel (texture index `i`) draws with: its key's, given one if
    /// new; out of slots, a candle copy falls back to its steady style and anything else
    /// to slot 0, and the texel is listed to try again. Counts the texel in the palette.
    /// Returns the slot and whether it is keyed.
    fn acquire(&mut self, i: u32, key: Option<StyleKey>) -> (u8, bool) {
        let Some(key) = key else { return (0, false) };
        if let Some(s) = self.palette.acquire(&key) {
            return (s, true);
        }
        self.delta.overflowed.push(i);
        if let Some(emit) = key.3
            && emit[3] >> 1 != 0
        {
            let steady = (key.0, key.1, key.2, Some([emit[0], emit[1], emit[2], emit[3] & 1]));
            if let Some(s) = self.palette.acquire(&steady) {
                return (s, true);
            }
        }
        self.style_overflow += 1;
        (0, false)
    }

    /// Write the prepared tick into `out`.
    fn fill(&mut self, view: &VoxelView<'_>, w: u32, h: u32, d: u32, out: VoxelStaging<'_>) {
        self.fill_with(view, w, h, d, out, Hint::default());
    }

    /// [`Packer::fill`] of a snapshot's views ([`snapshot`]): `hint` names the wet set the
    /// view itself cannot give, and the only pore ranges that can have moved.
    fn fill_with(&mut self, view: &VoxelView<'_>, w: u32, h: u32, d: u32, mut out: VoxelStaging<'_>, hint: Hint<'_>) {
        self.keys_tick += 1;
        let full = !(self.incremental && !self.delta.full);
        self.delta.last_full = full;
        // RB-UNTANGLE-2: this pack's shape bricks alone. A sink packing for itself never
        // cleared them, so a dig's bricks were marked again by every later pack.
        self.delta.shape.clear();
        if self.incremental && !self.delta.full {
            self.fill_delta(view, w, h, d, hint);
            let mut shape = std::mem::take(&mut self.delta.shape);
            shape.sort_unstable();
            shape.dedup();
            if !shape.is_empty() {
                self.core_shape.merge(CoreShape::Bricks(shape.clone()));
            }
            self.delta.shape = shape;
            for &(i, _, _) in &self.delta.changed {
                let i = i as usize;
                let (x, y, z) = (i % w as usize, (i / w as usize) % h as usize, i / (w as usize * h as usize));
                out.owed.mark(cubarium_gpu::voxel::brick_of(w, h, x as u32, y as u32, z as u32));
            }
        } else {
            self.fill_full(view, w, h, d);
            self.delta.shape.clear();
            self.core_shape = CoreShape::Whole;
            out.owed.mark_full();
            lap!("full pack");
        }
        self.delta.full = false;
        if let (Some(t), Some(list)) = (self.plants.as_mut(), out.plants.as_deref_mut()) {
            t.build(&mut self.palette, full, list);
            lap!("plant list");
        }
        // The pose table: the staged tick and its breaths, then this pack's poses.
        let entries = self.animals.pose_entries();
        if entries.len() > 1 {
            *out.poses = sleep::table(view.tick, FrameClock::TICK_WRAP, cubarium_voxel_fauna::DT);
            out.poses.entries[1..entries.len()].copy_from_slice(&entries[1..]);
        }
        // Every buffer carries the whole style table (16 KiB); the images take it when its
        // version moved.
        self.palette.write(out.styles, out.emit_curves);
        *out.styles_key = self.palette.version();
        lap!("tables");
        // SKY-PLANES: the roof and the sky only where they moved since this buffer's, if known.
        let (pw, ph) = (w, h);
        if out.write[PLANE_ROOF] {
            match &out.regions[PLANE_ROOF] {
                Some(boxes) => boxes.iter().for_each(|b| b.copy(pw, ph, out.roof, &self.roof)),
                None => out.roof.copy_from_slice(&self.roof),
            }
        }
        if out.write[PLANE_GLYPHS] {
            out.glyphs.copy_from_slice(&self.glyphs);
        }
        if let Some(l) = &self.light {
            if out.write[PLANE_SKY] {
                match &out.regions[PLANE_SKY] {
                    Some(boxes) => boxes.iter().for_each(|b| b.copy(pw, ph, out.sky, &l.sky)),
                    None => out.sky.copy_from_slice(&l.sky),
                }
            }
            if out.write[PLANE_CANOPY] {
                out.canopy.copy_from_slice(&l.canopy_plane);
            }
            if out.write[PLANE_GLOW] {
                let glow = if self.incremental { &l.glow_set.bytes } else { &l.glow.bytes };
                out.glow.copy_from_slice(glow);
            }
        }
        cubarium_gpu::voxel::write_upload(&self.delta.master, w, h, d, out.owed, out.voxels, out.carried);
        lap!("upload");
    }

    /// **DIG-PATH**: bring what the pack keeps of the terrain to `view`'s where the change
    /// record says it moved, instead of packing in full: the cells of the dirty 8^3 bricks
    /// whose material changed (against `roof_materials`) are composed this pack (their
    /// bricks alone uploaded), the roof columns over them rebuilt and the pore bytes of the columns through them read
    /// again, the glow's air counts moved by their solidity flips. The sky plane's bake
    /// starts again as on a full pack (its worker re-bakes locally, SKY-BAKE-LOCAL); the
    /// stands restamp only what the flips reach (DIG-512, [`Packer::stand_patch`]), and the
    /// weather's column tops are read again in the changed columns alone. Returns the bricks and changed cells, or `None` when the edit cannot be
    /// patched — the switch is off, the pack is full anyway, another world, no list since
    /// the terrain packed last — or the list holds more than a quarter of the world's
    /// bricks: past that the voxel upload goes whole anyway
    /// ([`cubarium_gpu::voxel::write_upload`]) and so does the pack.
    fn patch_terrain(&mut self, view: &VoxelView<'_>, hint: Hint<'_>, world: Option<u64>) -> Option<(usize, usize)> {
        use cubarium_gpu::voxel::{BRICK, brick_dims};
        let n = view.material.len();
        if !self.terrain_patch
            || !self.incremental
            || self.delta.full
            || world.is_none()
            || self.roof_world != world
            || self.roof_materials.len() != n
            || self.delta.master.len() != n
        {
            return None;
        }
        let from = self.roof_version?;
        let c = view.config;
        let (w, h, d) = (c.width, c.height, c.depth);
        let (bw, bh, bd) = brick_dims(w, h, d);
        let mut bricks: Vec<u32> = match (hint.dirty, hint.terrain) {
            (Some((f, b)), _) => {
                if f != from {
                    return None;
                }
                b.to_vec()
            }
            // A snapshot without a list: whole.
            (None, Some(_)) => return None,
            (None, None) => view
                .terrain_changes_since(from)?
                .map(|e| {
                    let (x, y, z) = c.coords(e.cell as usize);
                    cubarium_gpu::voxel::brick_of(w, h, x, y, z)
                })
                .collect(),
        };
        bricks.sort_unstable();
        bricks.dedup();
        let total = (bw * bh * bd) as usize;
        if bricks.len() * 4 > total {
            return None;
        }
        // The cells that changed, world order, with their old material.
        let (wu, hu, du) = (w as usize, h as usize, d as usize);
        let mut changed: Vec<(usize, Material)> = Vec::new();
        for &b in &bricks {
            let (bx, by, bz) = (b % bw, (b / bw) % bh, b / (bw * bh));
            for y in by * BRICK..((by + 1) * BRICK).min(h) {
                for z in bz * BRICK..((bz + 1) * BRICK).min(d) {
                    let row = (y as usize * du + z as usize) * wu;
                    for x in bx * BRICK..((bx + 1) * BRICK).min(w) {
                        let src = row + x as usize;
                        let now = view.material[src];
                        let was = self.roof_materials[src];
                        if was != now {
                            changed.push((src, was));
                            self.roof_materials[src] = now;
                        }
                    }
                }
            }
        }
        self.roof_version = Some(view.terrain_version);
        lap!("patch cells");
        if changed.is_empty() {
            return Some((bricks.len(), 0));
        }
        changed.sort_unstable_by_key(|c| c.0);
        // The texels to compose.
        let tex = |src: usize| {
            let (x, rest) = (src % wu, src / wu);
            let (z, y) = (rest % du, rest / du);
            ((z * hu + y) * wu + x) as u32
        };
        self.delta.terrain_cells.extend(changed.iter().map(|&(src, _)| tex(src)));
        // The free camera's core: one box per brick column of changed cells, its rows those
        // the changes span.
        if !matches!(self.core_terrain, CoreTerrain::Whole) {
            let mut columns: rustc_hash::FxHashMap<(u32, u32), (u32, u32)> = Default::default();
            for &(src, _) in &changed {
                let (x, y, z) = c.coords(src);
                let e = columns.entry((x / BRICK, z / BRICK)).or_insert((y, y));
                *e = (e.0.min(y), e.1.max(y));
            }
            let mut boxes = match std::mem::take(&mut self.core_terrain) {
                CoreTerrain::Boxes(b) => b,
                _ => Vec::new(),
            };
            boxes.extend(columns.into_iter().map(|((bx, bz), (y0, y1))| cubarium_gpu::wgpu_backend::render_core::skycut::CellBox {
                x: bx * BRICK..((bx + 1) * BRICK).min(w),
                y: y0..y1 + 1,
                z: bz * BRICK..((bz + 1) * BRICK).min(d),
            }));
            // A list nobody takes (the free camera off) stops growing: whole.
            self.core_terrain = if boxes.len() > 4096 { CoreTerrain::Whole } else { CoreTerrain::Boxes(boxes) };
        }
        // The roof over each changed column.
        let mut cols: Vec<usize> = changed.iter().map(|&(src, _)| (src / wu % du) * wu + src % wu).collect();
        cols.sort_unstable();
        cols.dedup();
        self.tops_patch = Some((from, view.terrain_version, cols.iter().map(|&c| c as u32).collect()));
        let mut roof_moved = false;
        for &col in &cols {
            let (x, z) = (col % wu, col / wu);
            let mut nearest: Option<usize> = None;
            for y in (0..hu).rev() {
                let b = nearest.map_or(0, |r| (r - y).min(255) as u8);
                let at = (z * hu + y) * wu + x;
                roof_moved |= self.roof[at] != b;
                self.roof[at] = b;
                if view.material[(y * du + z) * wu + x].is_solid() {
                    nearest = Some(y);
                }
            }
        }
        if roof_moved {
            // SKY-PLANES: the changed columns' whole height, per slab their span of `x`;
            // slabs of the same span in one box (`cols` is in slab order).
            let mut boxes: Vec<cubarium_gpu::voxel::PlaneBox> = Vec::new();
            for &col in &cols {
                let (x, z) = ((col % wu) as u32, (col / wu) as u32);
                match boxes.last_mut() {
                    Some(b) if b.z0 == z => (b.x0, b.x1) = (b.x0.min(x), b.x1.max(x + 1)),
                    _ => boxes.push(cubarium_gpu::voxel::PlaneBox { x0: x, x1: x + 1, y0: 0, y1: h, z0: z, z1: z + 1 }),
                }
            }
            let mut merged: Vec<cubarium_gpu::voxel::PlaneBox> = Vec::new();
            for b in boxes {
                match merged.last_mut() {
                    Some(m) if m.z1 == b.z0 && (m.x0, m.x1) == (b.x0, b.x1) => m.z1 = b.z1,
                    _ => merged.push(b),
                }
            }
            self.plane_notes.push((PLANE_ROOF, self.roof_key, self.roof_key + 1, merged));
            self.roof_key += 1;
        }
        lap!("patch roof");
        // RB-PACK: the pore ranges of each column through a changed cell (its soil was laid
        // out again) are read at the fill.
        let plane = wu * c.depth as usize;
        for &(src, _) in &changed {
            self.delta.pore_read_again(src % plane);
        }
        // The terrain's readers on other threads and in the lit tier.
        let flips: Vec<(u32, u32, u32, bool)> = changed
            .iter()
            .filter(|&&(src, was)| was.is_solid() != view.material[src].is_solid())
            .map(|&(src, _)| {
                let (x, y, z) = c.coords(src);
                (x, y, z, !view.material[src].is_solid())
            })
            .collect();
        if self.stand_patch {
            // DIG-512: the stands read the terrain as solidity alone.
            if !flips.is_empty() {
                self.stands.terrain_flipped(flips.iter().map(|&(x, y, z, _)| (x, y, z)));
            }
        } else {
            self.stands.reset_incremental();
        }
        if let Some(l) = &mut self.light {
            if l.bake {
                l.submitted += 1;
                l.current = false;
                l.worker.submit(l.submitted, view.config, view.material);
            }
            lap!("patch sky");
            l.glow.edit_terrain(&flips);
            l.glow_set.edit_terrain(&flips);
            lap!("patch glow");
        }
        Some((bricks.len(), changed.len()))
    }

    /// The full pack into `master`, and everything the change-only pack keeps reset to it.
    fn fill_full(&mut self, view: &VoxelView<'_>, w: u32, h: u32, d: u32) {
        // The plants and animals' cells, in texture order: composed below, over the terrain.
        self.overlay.clear();
        let index = |(x, y, z): (u32, u32, u32)| VoxelStaging::index(w, h, x, y, z) as u32;
        self.overlay.extend(self.stands.cells().map(index));
        self.overlay.extend(self.animals.cells().map(index));
        self.overlay.extend(
            self.ease_holds.iter().filter(|(_, h)| matches!(h, Hold::Ghost(..))).map(|(&c, _)| c),
        );
        if let Some(t) = &mut self.plants {
            self.overlay.extend(t.ghost_cells());
            t.take_held(|_| {});
        }
        self.ease_dirty.clear();
        self.overlay.sort_unstable();
        self.overlay.dedup();
        // GLOW-EASE round 2: what each plant cell drew, for a colour swap to start from, as
        // the change-only pack would read it, before the table is emptied. RB-PACK-3-STYLES:
        // every cell composed below (a plant's ghost too), as the change-only pack reads
        // every cell it composes.
        let mut held_keys: rustc_hash::FxHashMap<u32, StyleKey> = Default::default();
        if self.style_fades.on() && !self.delta.master.is_empty() {
            for &i in &self.overlay {
                if let Some(k) = self.held_key(i as usize) {
                    held_keys.insert(i, k);
                }
            }
        }
        self.palette.reset();
        self.delta.overflowed.clear();
        self.delta.terrain_cells.clear();
        let (wu, hu, du) = (w as usize, h as usize, d as usize);
        let mats = &view.config.materials;
        let master = &mut self.delta.master;
        // Material and water, every voxel, walking the world's `(y · depth + z) · width
        // + x` rows into the texture's `(z · height + y) · width + x` rows: both run x
        // fastest, so each row is one contiguous read and one contiguous write.
        for y in 0..hu {
            for z in 0..du {
                let src = (y * du + z) * wu;
                let dst = (z * hu + y) * wu;
                let material = &view.material[src..src + wu];
                let free = &view.free[src..src + wu];
                for (x, texel) in master[dst..dst + wu].iter_mut().enumerate() {
                    *texel = texel_of(mats, material[x], free[x], view.pore(src + x), PART_NONE, 0, 0);
                }
            }
        }
        self.delta.keyed.fill(0);
        // Then the plants and animals, only where they stand, in texture order.
        let overlay = std::mem::take(&mut self.overlay);
        let mut composed = Vec::new();
        for &i in &overlay {
            let i = i as usize;
            if let Some((mut t, key)) = self.overlay(view, i, w, h) {
                let held = held_keys.get(&(i as u32)).copied();
                let key = self.faded_key(i, &t, key, held);
                let (slot, keyed) = self.acquire(i as u32, key);
                t.0[3] = slot;
                self.delta.master[i] = t;
                self.delta.set_keyed(i, keyed);
                composed.push(i as u32);
            }
        }
        // RB-PACK-3-STYLES: a cell drawn by nothing this pack (its plant gone) ends its swap,
        // as the change-only pack ends it when it composes the cell (`faded_key`). Kept, it
        // drew its stale blend if a plant came back to it, and held a group's slots.
        if self.style_fades.cells().next().is_some() {
            self.style_fades.retain(|c| composed.binary_search(&c).is_ok());
        }
        self.overlay = overlay;
        // The vines last, into the air cells nothing else claimed.
        let old_vines = std::mem::take(&mut self.vine_at);
        self.vine_switches(&old_vines, w, h);
        for c in self.vines.iter().filter(|c| c.kind.tiled()) {
            let i = VoxelStaging::index(w, h, c.x, c.y, c.z);
            self.vine_at.insert(i as u32, *c);
            if let Some(t) = Packer::with_vine(self.delta.master[i], c, self.vine_fades.drawn(i as u32)) {
                self.delta.master[i] = t;
            }
        }
        // What the change-only pack diffs against from here.
        let delta = &mut self.delta;
        // RB-PACK: the journals' keys for what was just read whole (a view without them
        // leaves `None`: its next change-only pack compares everything).
        delta.free_key = view.free_water_key();
        delta.soil_key = view.soil_water_key();
        delta.wet_from_master();
        self.wet = delta.wet_count > 0;
        delta.pore_rebuild(view);
        delta.animals.clear();
        delta.animals.extend(self.animals.cells().map(index));
    }

    /// The change-only pack: compose the cells something may have changed in, and mark
    /// the brick of every texel that did.
    fn fill_delta(&mut self, view: &VoxelView<'_>, w: u32, h: u32, d: u32, hint: Hint<'_>) {
        let (wu, hu, du) = (w as usize, h as usize, d as usize);
        let mats = &view.config.materials;
        let tex = |src: usize| {
            let (x, rest) = (src % wu, src / wu);
            let (z, y) = (rest % du, rest / du);
            ((z * hu + y) * wu + x) as u32
        };
        let delta = &mut self.delta;
        delta.dirty.clear();
        // DIG-PATH: the texels a terrain patch changed.
        for i in std::mem::take(&mut delta.terrain_cells) {
            delta.mark(i);
        }
        // The texels that overflowed the style table, while it has room again.
        if !delta.overflowed.is_empty() && self.palette.live() < MAX_STYLES {
            for i in std::mem::take(&mut delta.overflowed) {
                delta.mark(i);
            }
        }
        // RB-PACK: what each water channel's journal says changed since this packer last
        // read it: the hint's bricks (a snapshot's), or the view's own journal (a live
        // world's), else everything. The keys move to what is read now.
        let (bw, bh) = (w.div_ceil(cubarium_gpu::voxel::BRICK), h.div_ceil(cubarium_gpu::voxel::BRICK));
        let unbrick = |b: u32| ((b % bw) as usize, ((b / bw) % bh) as usize, (b / (bw * bh)) as usize);
        let journal = |key: Option<(u64, u64)>, ask: fn(&VoxelView<'_>, (u64, u64)) -> Option<cubarium_voxel::water_journal::TileChanges>| {
            key.and_then(|k| ask(view, k))
        };
        let free_ch = match hint.free {
            WaterHint::Ask => journal(delta.free_key, |v, k| v.free_water_changes_since(k)),
            _ => None,
        };
        let soil_ch = match hint.pore {
            WaterHint::Ask => journal(delta.soil_key, |v, k| v.soil_water_changes_since(k)),
            _ => None,
        };
        count!("#soil journal", soil_ch.as_ref().map_or(-1.0, |c| c.len() as f64));
        count!("#free journal", free_ch.as_ref().map_or(-1.0, |c| c.len() as f64));
        // The free-water bricks' cells are read only while fewer than the cells wet now and
        // before (rain rewrites every wet brick each tick: the wet set is then cheaper).
        let wet_now = delta.wet_count;
        let free_ch = free_ch.filter(|c| !c.is_dense() && c.len() * cubarium_gpu::voxel::BRICK.pow(3) as usize <= wet_now);
        let soil_ch = soil_ch.filter(|c| !c.is_dense());
        delta.free_key = match &free_ch {
            Some(ch) => Some(ch.key()),
            None => view.free_water_key(),
        };
        delta.soil_key = match &soil_ch {
            Some(ch) => Some(ch.key()),
            None => view.soil_water_key(),
        };
        // Free water: the cells of the changed bricks; or the cells that hold it now and the
        // cells that held it.
        let mut free_bricks: Vec<(usize, usize, usize)> = Vec::new();
        let by_bricks = match (hint.free, &free_ch) {
            (WaterHint::Bricks(b), _) => {
                free_bricks.extend(b.iter().map(|&b| unbrick(b)));
                true
            }
            (WaterHint::Ask, Some(ch)) => {
                free_bricks.extend(ch.iter().map(|(x, y, z)| (x as usize, y as usize, z as usize)));
                true
            }
            _ => false,
        };
        let mut cells = std::mem::take(&mut delta.wet_cells);
        if by_bricks {
            let bk = cubarium_gpu::voxel::BRICK as usize;
            for &(bx, by, bz) in &free_bricks {
                let (x0, x1) = (bx * bk, (bx * bk + bk).min(wu));
                for y in by * bk..(by * bk + bk).min(hu) {
                    for z in bz * bk..(bz * bk + bk).min(du) {
                        let (src, dst) = ((y * du + z) * wu, (z * hu + y) * wu);
                        for x in x0..x1 {
                            if water_byte(view.free[src + x]) != delta.master[dst + x].0[1] {
                                delta.mark((dst + x) as u32);
                            }
                        }
                    }
                }
            }
            count!("#free bricks", free_bricks.len());
        } else {
            let trusted = match hint.wet {
                Some(wet) => {
                    cells.clear();
                    cells.extend_from_slice(wet);
                    true
                }
                None => view.wet_cells(&mut cells),
            };
            if trusted {
                for &src in &cells {
                    let i = tex(src);
                    if water_byte(view.free[src]) != delta.master[i as usize].0[1] {
                        delta.mark(i);
                    }
                }
            } else {
                // No trusted wet set (a world loaded and not yet stepped): look at every cell.
                for src in 0..view.free.len() {
                    let i = tex(src);
                    if water_byte(view.free[src]) != delta.master[i as usize].0[1] {
                        delta.mark(i);
                    }
                }
            }
            // The texels that held water.
            for k in 0..delta.wet_bits.len() {
                let mut word = delta.wet_bits[k];
                while word != 0 {
                    let i = k * 64 + word.trailing_zeros() as usize;
                    word &= word - 1;
                    let (x, rest) = (i % wu, i / wu);
                    let (y, z) = (rest % hu, rest / hu);
                    let src = (y * du + z) * wu + x;
                    if water_byte(view.free[src]) != delta.master[i].0[1] {
                        delta.mark(i as u32);
                    }
                }
            }
            count!("#free bricks", -1.0);
        }
        delta.wet_cells = cells;
        lap!("free water");
        // Pore water: the columns of the bricks the soil's journal names (a snapshot's hint
        // or the view's own), else every column, read again against the bytes they were
        // packed with.
        let all = match (hint.pore, &soil_ch) {
            (WaterHint::Bricks(bricks), _) => {
                for &b in bricks {
                    let (bx, _, bz) = unbrick(b);
                    delta.pore_brick_cols(bx, bz, wu, du);
                }
                count!("#pore bricks", bricks.len());
                false
            }
            (WaterHint::Ask, Some(ch)) => {
                for (bx, _, bz) in ch.iter() {
                    delta.pore_brick_cols(bx as usize, bz as usize, wu, du);
                }
                count!("#pore bricks", ch.len());
                false
            }
            _ => {
                count!("#pore bricks", -1.0);
                true
            }
        };
        let read = delta.pore_update(view, all);
        count!("#pore columns", read);
        lap!("pore water");
        // The stands' dirty cells and their neighbours along x, whose silhouette glyph
        // reads them.
        for &g in self.stands.dirty() {
            let (x, y, z) = self.stands.xyz(g);
            for dx in [w - 1, 0, 1] {
                delta.mark(VoxelStaging::index(w, h, (x + dx) % w, y, z) as u32);
            }
        }
        // The plant cells of every column the canopy or the crown counts moved.
        let cols = std::mem::take(&mut delta.canopy_cols);
        for &col in &cols {
            let (x, z) = (col % w, col / w);
            for y in 0..h {
                if self.stands.at(i64::from(x), i64::from(y), z) != Part::None {
                    delta.mark(VoxelStaging::index(w, h, x, y, z) as u32);
                }
            }
        }
        delta.canopy_cols = cols;
        // GLOW-EASE's held cells, where a hold began or ended.
        for &i in &self.ease_dirty {
            delta.mark(i);
        }
        // CELL-SHRINK: the plant cells leaving, where a hold began or ended.
        if let Some(t) = &mut self.plants {
            t.take_held(|i| delta.mark(i));
        }
        self.ease_dirty.clear();
        // GLOW-EASE round 2: every cell part way through a colour swap moves on this pack.
        for i in self.style_fades.cells() {
            delta.mark(i);
        }
        // Round 3: a vine cell whose waiting tile began fading in carries its own again.
        for &i in &self.vine_restarted {
            delta.mark(i);
        }
        lap!("plant cells");
        // The animals: where they were and where they are.
        let index = |(x, y, z): (u32, u32, u32)| VoxelStaging::index(w, h, x, y, z) as u32;
        let before = std::mem::take(&mut delta.animals);
        for &i in &before {
            delta.mark(i);
        }
        let mut now = before;
        now.clear();
        now.extend(self.animals.cells().map(index));
        for &i in &now {
            delta.mark(i);
        }
        delta.animals = now;
        // The vine's tile cells, when they were rebuilt.
        if self.vines_moved {
            let old = std::mem::take(&mut self.vine_at);
            for &i in old.keys() {
                delta.mark(i);
            }
            for c in self.vines.iter().filter(|c| c.kind.tiled()) {
                let i = VoxelStaging::index(w, h, c.x, c.y, c.z) as u32;
                self.vine_at.insert(i, *c);
                delta.mark(i);
            }
            self.vine_switches(&old, w, h);
        }

        lap!("animal+vine cells");
        // Compose each, and keep what changed. RB-PACK-3-STYLES: in texture order, as the
        // full pack composes: swaps short of style slots start first come
        // (`StyleFades::draw`), so the order picks which start this pack.
        let mut dirty = std::mem::take(&mut self.delta.dirty);
        if self.style_fades.on() {
            dirty.sort_unstable();
        }
        let mut changed = std::mem::take(&mut self.delta.changed);
        changed.clear();
        for &i in &dirty {
            let iu = i as usize;
            self.delta.dirty_bits[iu / 64] = 0;
            let (x, rest) = (iu % wu, iu / wu);
            let (y, z) = (rest % hu, rest / hu);
            let src = (y * du + z) * wu + x;
            let base = texel_of(mats, view.material[src], view.free[src], view.pore(src), PART_NONE, 0, 0);
            let (mut t, key) = self.overlay(view, iu, w, h).unwrap_or((base, None));
            if let Some(c) = self.vine_at.get(&i)
                && let Some(v) = Packer::with_vine(t, c, self.vine_fades.drawn(i))
            {
                t = v;
            }
            let held = self.held_key(iu);
            let key = self.faded_key(iu, &t, key, held);
            let held = self.delta.master[iu];
            let same = held.0[..3] == t.0[..3]
                && match (&key, self.delta.is_keyed(iu)) {
                    (Some(k), true) => {
                        self.palette.key(held.style()).is_some_and(|hk| palette::key_bits(hk) == palette::key_bits(k))
                    }
                    (None, false) => held.0[3] == t.0[3],
                    _ => false,
                };
            if !same {
                changed.push((i, t, key));
            }
        }
        lap!("compose");
        count!("#dirty", dirty.len());
        count!("#changed", changed.len());
        count!("#stand dirty", self.stands.dirty().len());
        count!("#canopy cols", self.delta.canopy_cols.len());
        // Free what the changed texels drew with before taking what they draw with now, so
        // a frame needs no more slots than the full pack of it would.
        for &(i, _, _) in &changed {
            let iu = i as usize;
            if self.delta.is_keyed(iu) {
                self.palette.release(self.delta.master[iu].style());
            }
        }
        for k in 0..changed.len() {
            let (i, mut t, key) = changed[k];
            let iu = i as usize;
            // RB-UNTANGLE: a change of mesh class (terrain or a stamped part) is a shape change;
            // water, wetness and colour never are.
            if mesher_class(self.delta.master[iu]) != mesher_class(t) {
                let (x, y, z) = cell_xyz(i, w, h);
                self.delta.shape.push(cubarium_gpu::voxel::brick_of(w, h, x, y, z));
            }
            if key.is_some() {
                let (slot, keyed) = self.acquire(i, key);
                t.0[3] = slot;
                self.delta.set_keyed(iu, keyed);
            } else {
                self.delta.set_keyed(iu, false);
            }
            self.delta.set_wet(iu, t);
            self.delta.master[iu] = t;
        }
        self.delta.dirty = dirty;
        self.delta.dirty.clear();
        self.delta.changed = changed;
        // A texel that overflowed twice while the table stayed full is listed once.
        if self.delta.overflowed.len() > 1 {
            self.delta.overflowed.sort_unstable();
            self.delta.overflowed.dedup();
        }
        lap!("palette");
        // RB-PACK: the wet texels are kept as `master` is written (`Delta::set_wet`).
        self.wet = self.delta.wet_count > 0;
    }
}

/// The mesh primary's class of a texel ([`cubarium_gpu::wgpu_backend::mesh_core::mesher::class_of`]).
#[inline]
fn mesher_class(t: VoxelTexel) -> u8 {
    cubarium_gpu::wgpu_backend::mesh_core::mesher::class_of(t.0)
}

/// Whether a texel draws a plant (a part, not an animal's): what a colour swap fades.
#[inline]
fn is_plant(t: &VoxelTexel) -> bool {
    t.part() != PART_NONE && t.part() != PART_ANIMAL_INTERIM
}

/// Texture index `cell` as its voxel, in a `w × h` wide and high volume.
#[inline]
fn cell_xyz(cell: u32, w: u32, h: u32) -> (u32, u32, u32) {
    (cell % w, (cell / w) % h, cell / (w * h))
}

/// The free-water byte a texel holding `free` packs ([`texel_of`]'s `g`).
#[inline]
fn water_byte(free: f64) -> u8 {
    let free = free as f32;
    VoxelTexel::pack_glyph(0, PART_NONE, 0, free, free <= cpu::WATER_EPSILON, 0.0, 0).0[1]
}

/// The pore-water byte a porous texel holding `pore` packs ([`texel_of`]'s `b`).
#[inline]
fn pore_byte(pore: f64) -> u8 {
    // `quantise(pore.clamp(0, 1) as f32)` without its branches, so a run vectorises: a NaN
    // clamps to NaN and casts to 0, as `quantise` answers it.
    let v = pore.clamp(0.0, 1.0) as f32;
    (v * 255.0 + 0.5) as u8
}

/// A slice of materials as its bytes, for a fast whole-terrain compare (`Material` is a
/// one-byte fieldless enum: `bytemuck::NoUninit`).
fn material_bytes(m: &[Material]) -> &[u8] {
    bytemuck::cast_slice(m)
}

/// One voxel's texel: its material and water, and whatever part stands in it. `mats` is
/// the world's own `config.materials`: a material it gives no pore space shows no pore
/// water.
#[inline]
fn texel_of(
    mats: &Materials,
    m: Material,
    free: f64,
    pore: f64,
    part: u8,
    glyph: u8,
    slot: u8,
) -> VoxelTexel {
    let free = free as f32;
    let pore = if mats.pore_capacity(m) > 0.0 {
        pore.clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    VoxelTexel::pack_built(
        m as u8,
        part,
        glyph,
        free,
        free <= cpu::WATER_EPSILON,
        pore,
        slot,
    )
}

/// `VoxelPresenter::build_roof` in the roof texture's own index order: voxels from each
/// one up to the nearest solid above it in its own column, `0` where the column is open
/// to the sky, clamped into a byte. Walked a whole row of columns at a time, top down, so
/// every read and write runs along x.
///
/// The clamp is lossless where it matters: `roof_shade` is `ROOF_LIGHT + (1 −
/// ROOF_LIGHT)(1 − e^−(gap−1)/4)`, which is within 1e-5 of full light by a gap of 50 and
/// so within a thousandth of an 8-bit code long before 255.
fn roof_table(material: &[Material], w: u32, h: u32, d: u32, out: &mut [u8]) {
    let (w, h, d) = (w as usize, h as usize, d as usize);
    let mut nearest: Vec<Option<usize>> = vec![None; w];
    for z in 0..d {
        nearest.fill(None);
        for y in (0..h).rev() {
            let src = (y * d + z) * w;
            let dst = (z * h + y) * w;
            for x in 0..w {
                out[dst + x] = nearest[x].map_or(0, |r| (r - y).min(255) as u8);
                if material[src + x].is_solid() {
                    nearest[x] = Some(y);
                }
            }
        }
    }
}

/// The gain of each candle curve at `seconds` (index 0 and every curve with the candle off
/// at 1): what an emitter on that curve is drawn and casts light times.
fn candle_gains(candle: Option<Candle>, seconds: f64) -> [f32; candle::CLASSES as usize + 1] {
    let mut gains = [1.0; candle::CLASSES as usize + 1];
    if let Some(c) = candle {
        for (k, g) in gains.iter_mut().enumerate().skip(1) {
            *g = c.class_brightness(k as u8, seconds);
        }
    }
    gains
}

/// Fine caps follow the same curve as their coarse cells. A picture can show
/// thousands of caps, but needs each curve sampled only once at its own clock.
fn fine_glow(candle: Option<Candle>, seconds: f64) -> impl Fn(u64, cubarium_voxel_flora::Species) -> f32 {
    let gains = candle_gains(candle, seconds);
    move |stand, species| match candle {
        Some(c) if species == cubarium_voxel_flora::Species::Glowcap => gains[c.class_of(stand) as usize],
        _ => 1.0,
    }
}

/// An emissive colour and its whole-cell flag as a style key: the colour's bits, then 1
/// for a whole-cell emitter (`VoxelStyle::emit_whole`); a glowcap lip's candle curve
/// ([`candle_slot`]) rides above that bit.
fn emit_key(rgb: [f32; 3], whole: bool) -> [u32; 4] {
    [rgb[0].to_bits(), rgb[1].to_bits(), rgb[2].to_bits(), u32::from(whole)]
}

/// The texture role of a baked model cell (`cubarium_gpu::voxel::ROLE_*`); anything that
/// is not a model cell draws untextured.
fn role_of(tag: Option<Tag>) -> u8 {
    use cubarium_gpu::voxel::{ROLE_ACCENT, ROLE_BARK, ROLE_DRAPE, ROLE_LEAF, ROLE_NONE};
    match tag {
        None => ROLE_NONE,
        Some(Tag::Trunk) => ROLE_BARK,
        Some(Tag::Foliage(_) | Tag::Fallen(_)) => ROLE_LEAF,
        Some(Tag::Drape(_)) => ROLE_DRAPE,
        Some(Tag::Accent | Tag::Fruit) => ROLE_ACCENT,
    }
}

/// The pack before the cheap one, kept as the oracle `Packer` is tested against.
/// `VoxelPresenter::build_roof`, written into the roof texture's own index order:
/// voxels from each one up to the nearest solid above it in its own column, `0` where
/// the column is open to the sky, clamped into a byte.
///
/// The clamp is lossless where it matters: `roof_shade` is `ROOF_LIGHT + (1 −
/// ROOF_LIGHT)(1 − e^−(gap−1)/4)`, which is within 1e-5 of full light by a gap of 50 and
/// so within a thousandth of an 8-bit code long before 255.
#[cfg(test)]
fn roof_into(view: &VoxelView<'_>, w: u32, h: u32, d: u32, out: &mut [u8]) {
    for z in 0..d {
        for x in 0..w {
            let mut nearest: Option<u32> = None;
            for y in (0..h).rev() {
                out[VoxelStaging::index(w, h, x, y, z)] =
                    nearest.map_or(0, |r| (r - y).min(255) as u8);
                if view.material_at(i64::from(x), y, z).is_solid() {
                    nearest = Some(y);
                }
            }
        }
    }
}

/// [`VoxelParams`] from the presenter's own projection and constants.
///
/// Every colour and every coefficient is read out of [`crate::voxel::present`]. That
/// module is the definition of the picture; this function is the only place the GPU path
/// learns any of it, which is what keeps the two renderers from drifting.
pub fn params_of(cfg: &VoxelConfig, proj: Projection, roof_from_texture: bool) -> VoxelParams {
    use crate::present::srgb_linear;
    VoxelParams {
        s: proj.s,
        rise: proj.rise,
        base: proj.base,
        width: proj.width,
        height: proj.height,
        depth: proj.depth,
        wrap_z: cfg.sim.world.wrap().wrap_z,
        raster_w: u32::from(proj.raster_w),
        raster_h: u32::from(proj.raster_h),
        haze: cfg.haze,
        water_alpha: cfg.water_alpha,
        roof_from_texture,
        sky: cpu::sky(),
        sky_horizon: cpu::sky_horizon(),
        atmosphere: 0.0,
        rain_tick: 0.0,
        dither: cfg.dither,
        sky_gradient: cfg.sky_gradient,
        bedrock: srgb_linear(cpu::BEDROCK_SRGB),
        rock: srgb_linear(cpu::ROCK_SRGB),
        soil: srgb_linear(cpu::SOIL_SRGB),
        water_deep: srgb_linear(cpu::WATER_DEEP_SRGB),
        water_surface: srgb_linear(cpu::WATER_SURFACE_SRGB),
        light: srgb_linear(cpu::LIGHT_SRGB),
        haze_colour: srgb_linear(cpu::HAZE_SRGB),
        top_gain: cpu::TOP_GAIN,
        top_tint: cpu::TOP_TINT,
        top_back: cpu::TOP_BACK,
        rim: cpu::RIM,
        edge_dark: cpu::EDGE_DARK,
        top_edge: cpu::TOP_EDGE,
        riser_lean: cpu::RISER_LEAN,
        wet: cpu::WET,
        roof_light: cpu::ROOF_LIGHT,
        roof_falloff: cpu::ROOF_FALLOFF_VOXELS,
        skin_alpha_gain: cpu::SKIN_ALPHA_GAIN,
        water_top_alpha: cpu::WATER_TOP_ALPHA,
        plant_top_gain: cpu::PLANT_TOP_GAIN,
        plant_top_tint: cpu::PLANT_TOP_TINT,
        plant_rim: cpu::PLANT_RIM,
        crown_edge: cpu::CROWN_EDGE,
        crown_under: cpu::CROWN_UNDER,
        trunk_shade: cpu::TRUNK_SHADE,
        trunk_light_at: cpu::TRUNK_LIGHT_AT,
        lit: cfg.lighting == Lighting::Lit,
        torus_haze_start_worlds: cfg.light.torus_haze_start_worlds,
        torus_haze_ramp_worlds: cfg.light.torus_haze_ramp_worlds,
        torus_haze_curve: cfg.light.torus_haze_curve,
        torus_zoom_low_pitch_deg: cfg.light.torus_zoom_low_pitch_deg,
        torus_zoom_steep_pitch_deg: cfg.light.torus_zoom_steep_pitch_deg,
        torus_zoom_haze_fraction: cfg.light.torus_zoom_haze_fraction,
        torus_haze_enabled: cfg.light.torus_haze_enabled,
        horizon: horizon_of(&cfg.light, cfg.sim.world.voxel_m),
        camera_pitch_min_deg: cfg.light.camera_pitch_min_deg,
        shade_cap_under_px: cfg.light.shade_cap_under_px.max(0.0),
        shade_cap_texels: cfg.light.shade_cap_texels,
        one_light_full_px: cfg.light.one_light_full_px.clamp(0.0, 1.0),
        one_light_anchor: match cfg.light.one_light_anchor {
            cubarium_voxel::registry::OneLightAnchor::Face => cubarium_gpu::voxel::OneLightAnchor::Face,
            cubarium_voxel::registry::OneLightAnchor::Texel => cubarium_gpu::voxel::OneLightAnchor::Texel,
        },
        shade_cap_plants_under_px: cfg.light.shade_cap_plants_under_px.max(0.0),
        ambient_gain: cfg.light.ambient_gain,
        ambient_floor: cfg.light.ambient_floor.clamp(0.0, 1.0),
        light_levels: cfg.light.levels,
        ao_strength: cfg.light.ao.clamp(0.0, 1.0),
        ambient_colour: ambient_colour(cpu::sky(), cfg.light.ambient_tint),
        sun: sun_direction(cfg.light.sun),
        sun_tint: cfg.light.sun_tint.clamp(0.0, 1.0),
        water_absorb: cfg.light.water_absorb.max(0.0),
        reflect_gain: cfg.light.water_reflect.max(0.0),
        ripple: cfg.light.water_ripple.max(0.0),
        reflect_cells: cfg.light.water_reflect_cells,
        foam: cfg.light.water_foam.max(0.0),
        glint: cfg.light.water_glint.max(0.0),
        rain_rings: cfg.light.water_rain_rings.max(0.0),
        highlight: cfg.light.water_highlight,
        // Nothing to bloom without emitters: the passes are skipped.
        bloom: if cfg.lighting == Lighting::Lit && cfg.light.emission {
            cfg.light.bloom.max(0.0)
        } else {
            0.0
        },
        bloom_radius: cfg.light.bloom_radius,
        bloom_px: cfg.light.bloom_px,
        bloom_style: match cfg.light.bloom_style {
            crate::voxel::BloomStyle::Smooth => cubarium_gpu::bloom::BloomStyle::Smooth,
            crate::voxel::BloomStyle::Blocky => cubarium_gpu::bloom::BloomStyle::Blocky,
        },
        debug_flow: false,
        effects: cubarium_gpu::sunvis::Effects {
            shadows: cfg.light.shadows,
            reflections: cfg.light.reflections,
            volumetric: cfg.light.volumetric,
            glow: cfg.light.emission,
            ao: cfg.light.ao > 0.0,
            density: cfg.light.volumetric_density,
            falloff: cfg.light.volumetric_falloff,
            glow_weight: cfg.light.volumetric_glow,
        },
        day_sky: match cfg.light.day_sky {
            crate::voxel::DaySky::Warm => cubarium_gpu::weather::DaySky::Warm,
            crate::voxel::DaySky::Mint => cubarium_gpu::weather::DaySky::Mint,
            crate::voxel::DaySky::Lilac => cubarium_gpu::weather::DaySky::Lilac,
        },
        star_bloom: cfg.light.star_bloom.max(0.0),
        sun_disc: cfg.light.sun_disc.max(0.0),
        day_sky_brightness: cfg.light.day_sky_brightness.clamp(0.0, 2.0),
        night: night_light(&cfg.light),
        real: real_light(&cfg.light),
        fog_motion: cubarium_gpu::weather::FogMotion {
            mode: match cfg.light.fog_motion {
                crate::voxel::FogMotionKind::Fixed => cubarium_gpu::weather::FogMode::Fixed,
                crate::voxel::FogMotionKind::Breathing => cubarium_gpu::weather::FogMode::Breathing,
                crate::voxel::FogMotionKind::Flowing => cubarium_gpu::weather::FogMode::Flowing,
                crate::voxel::FogMotionKind::Deep => cubarium_gpu::weather::FogMode::Deep,
            },
            breath: cfg.light.fog_breath,
            breath_s: cfg.light.fog_breath_s,
            flow: cfg.light.fog_flow,
        },
        plants: (cfg.figures.plants == PlantDraw::Models).then(|| cfg.plants.motion()),
        drape_cords: cfg.drape.renderer(),
        film: cfg.water.depth_film(cfg.sim.world.voxel_m),
        built: cfg.built.look(),
    }
}

/// `[light] night_direct`, `night_direct_colour` and `night_ambient` as the renderer takes
/// them: strengths at 0 or more, the colour in linear light.
pub fn night_light(light: &crate::voxel::LightConfig) -> cubarium_gpu::weather::NightLight {
    cubarium_gpu::weather::NightLight {
        direct: light.night_direct.max(0.0),
        colour: light.night_direct_colour.map(|[r, g, b]| {
            cubarium_gpu::palette::srgb_linear(u32::from_be_bytes([0, r, g, b]))
        }),
        ambient: light.night_ambient.max(0.0),
    }
}

/// REAL-LIGHT's `[light]` knobs as the renderer takes them: the sun's colour in linear light,
/// strengths at 0 or more, the exposure's range ordered.
pub fn real_light(light: &crate::voxel::LightConfig) -> cubarium_gpu::weather::RealLight {
    let srgb = |[r, g, b]: [u8; 3]| cubarium_gpu::palette::srgb_linear(u32::from_be_bytes([0, r, g, b]));
    let lo = light.exposure_min.max(1e-4);
    cubarium_gpu::weather::RealLight {
        model: match light.model {
            crate::voxel::LightModelConfig::Lean => cubarium_gpu::weather::LightModel::Lean,
            crate::voxel::LightModelConfig::Real => cubarium_gpu::weather::LightModel::Real,
        },
        sun_colour: srgb(light.real_sun_colour),
        air: light.real_air.map(|a| a.max(0.0)),
        balance: light.real_balance.max(0.0),
        sun: light.real_sun.max(0.0),
        sky: light.real_sky.max(0.0),
        sky_scatter: light.real_sky_scatter.max(0.0),
        winter: light.winter_tint.clamp(0.0, 1.0),
        winter_span_deg: light.winter_span_deg.max(0.0),
        winter_sun: srgb(light.winter_sun_colour),
        winter_sky: srgb(light.winter_sky_colour),
        winter_sky_gain: light.winter_sky_gain.max(0.0),
        key: light.exposure_key.max(1e-4),
        adapt: light.exposure_adapt.clamp(0.0, 1.0),
        exposure_min: lo,
        exposure_max: light.exposure_max.max(lo),
        adapt_s: light.exposure_adapt_s.max(0.0),
        tone_start: light.tone_start.clamp(0.0, 0.99),
        tone_desaturate: light.tone_desaturate.max(0.0),
    }
}

/// The `sun` knob as the unit direction toward the sun, or zero (no sun) when it does
/// not point above the horizon or is not a direction at all.
fn sun_direction(sun: [f32; 3]) -> [f32; 3] {
    let len = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt();
    if !len.is_finite() || len <= 0.0 || sun[1] <= 0.0 {
        return [0.0; 3];
    }
    sun.map(|k| k / len)
}

/// The lit tier's ambient colour: white leaning `tint` of the way toward the sky's hue
/// (its colour over its brightest channel), rescaled to unit luminance so the tint moves
/// the hue and not the brightness. The palette's sky is the only colour it reads.
fn ambient_colour(sky: [f32; 3], tint: f32) -> [f32; 3] {
    let peak = sky[0].max(sky[1]).max(sky[2]);
    if peak.is_nan() || peak <= 0.0 {
        return [1.0; 3];
    }
    let t = tint.clamp(0.0, 1.0);
    let c = sky.map(|k| 1.0 + (k / peak - 1.0) * t);
    let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    if luma > 0.0 { c.map(|k| k / luma) } else { [1.0; 3] }
}

/// The face textures at this projection's level, from `cfg.textures_dir`, said once on
/// stderr. Anything wrong with them draws the faces solid rather than refusing to run.
pub fn load_textures(
    cfg: &VoxelConfig,
    under: Option<&std::path::Path>,
    params: &VoxelParams,
) -> VoxelTextures {
    if !cfg.textures && !cfg.vine_tiles {
        return VoxelTextures::empty(params.s, params.rise);
    }
    let dir = &cfg.textures_dir;
    if !dir.exists() {
        eprintln!(
            "cubarium voxel: no face textures at {}; drawing solid faces",
            dir.display()
        );
        return VoxelTextures::empty(params.s, params.rise);
    }
    let roots: Vec<&std::path::Path> = std::iter::once(dir.as_path()).chain(under).collect();
    if !cfg.textures {
        // `vine_tiles` alone: the vine's tile layer, every face solid.
        return match crate::voxel::textures::load_vine_layer(&roots, params.s, params.rise) {
            Ok((atlas, p)) => {
                eprintln!(
                    "cubarium voxel: vine tiles at {} px from {}: {} ({} missing); faces solid",
                    params.s,
                    dir.display(),
                    p.vine_tiles,
                    p.vine_missing,
                );
                atlas
            }
            Err(e) => {
                eprintln!(
                    "cubarium voxel: the vine tiles in {} did not load ({e:#}); drawing plain vine cells",
                    dir.display()
                );
                VoxelTextures::empty(params.s, params.rise)
            }
        };
    }
    match crate::voxel::textures::load_layers(&roots, params.s, params.rise) {
        Ok((atlas, p)) => {
            let slots = atlas.mask().count_ones();
            eprintln!(
                "cubarium voxel: face textures at {} px from {}: {slots} of {} faces \
                 ({} override, {} level, {} derived here, {} repeated variants); \
                 {} species faces; {} vine tiles ({} missing)",
                params.s,
                roots
                    .iter()
                    .map(|r| r.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" over "),
                cubarium_gpu::voxel::TEXTURE_SLOTS.len(),
                p.overrides,
                p.levels,
                p.derived,
                p.repeated,
                p.species_faces,
                p.vine_tiles,
                p.vine_missing,
            );
            atlas
        }
        Err(e) => {
            eprintln!(
                "cubarium voxel: the face textures in {} did not load ({e:#}); drawing solid faces",
                dir.display()
            );
            VoxelTextures::empty(params.s, params.rise)
        }
    }
}

/// Refuse a world the renderer cannot hold, before the device is opened.
pub fn check(proj: Projection) -> Result<()> {
    if proj.cropped {
        // Not a refusal in the CPU presenter either — it says so and carries on — but a
        // cropped strip on the GPU costs the same as an uncropped one and hides rows the
        // operator asked for, so it is worth saying twice.
        eprintln!(
            "cubarium voxel: --sink gpu is drawing a cropped strip ({} rows of {})",
            proj.raster_h,
            proj.full_height()
        );
    }
    if u32::from(proj.raster_w) != proj.width * proj.s {
        bail!("the projection's raster is not the strip's own width");
    }
    Ok(())
}

/// RTX-APP: the app's setting (`wgpu_backend::allow_ray_queries`) holds from the next frame
/// on: off, the sun is marched even on a device opened with ray queries.
pub(crate) fn sun_allowed(look: cubarium_gpu::wgpu_backend::render_core::CoreLook) -> cubarium_gpu::wgpu_backend::render_core::CoreLook {
    use cubarium_gpu::wgpu_backend::render_core::{CoreLook, SunPath};
    if look.sun.hardware() && !cubarium_gpu::wgpu_backend::ray_queries_allowed() {
        CoreLook { sun: SunPath::March, ..look }
    } else {
        look
    }
}

/// What a mesh frame of `core` needs before it is recorded (the sink's
/// [`VoxelGpuSink::render_core`] and the free camera's asynchronous path): MESH-GLYPHS' meshes
/// from the pack's own `cells` (what the volume was uploaded from), so no frame or edit reads
/// the volume back; and RTX-APP's hardware sun once its pipelines are compiled (`warm`, off
/// the frame path), the march until then and on a device without ray queries.
pub(crate) fn mesh_frame_inputs(
    core: &mut cubarium_gpu::wgpu_backend::render_core::RenderCore,
    gpu: &Arc<Gpu>,
    renderer: &VoxelRenderer,
    cells: &[VoxelTexel],
    look: cubarium_gpu::wgpu_backend::render_core::CoreLook,
) -> Result<Option<cubarium_gpu::wgpu_backend::mesh_core::Remesh>> {
    if !matches!(look.primary, cubarium_gpu::wgpu_backend::render_core::Primary::Mesh { .. }) {
        return Ok(None);
    }
    // DIG-PATH (D5): queued, never waited on; the frame's submission orders the writes.
    let remesh = core.sync_meshes_queued(gpu, renderer, cells)?;
    // WARM-KEY: the pipelines of the mode this look traces in (the app's warmed ahead; another
    // mode's compiled off the frame path when first asked).
    #[cfg(feature = "rtx")]
    if let Some(mode) = core.hardware_sun_missing(&look)
        && let Some(p) = warm::hardware_sun_for(gpu, core.mesh_pipelines(), mode, look.water_passes())
    {
        core.set_hardware_sun(gpu, p)?;
        eprintln!("cubarium free camera: the sun is traced in hardware from now on ({mode:?}, once its structures are made)");
    }
    Ok(remesh)
}

#[cfg(test)]
mod tests {
    //! The cheap pack against the one it replaced. The bar is equal texels in every plane
    //! the GPU reads, through the two alternating staging buffers and the slow planes'
    //! keys, across the edits that move what a pack keeps between ticks.

    use super::oracle::{Frame, PackOracle};
    use super::*;
    use crate::voxel::stand::Style;
    use cubarium_gpu::voxel::{BrickOwed, Carried, SlowPlanes, apply_upload};
    use cubarium_voxel::{Command, Config};
    use cubarium_voxel_fauna::{Command as FaunaCommand, FaunaConfig};
    use cubarium_voxel_flora::{Command as FloraCommand, FloraConfig, Species};

    #[test]
    fn fine_glow_follows_each_candle_curve_on_the_picture_clock() {
        let c = Candle { min: 0.25, period_s: 8.25 };
        let off = Candle { min: 1.0, ..c };
        for seconds in [0.0, 0.016, 5.625, 14400.25] {
            let glow = fine_glow(Some(c), seconds);
            let mut seen = [false; candle::CLASSES as usize];
            for id in 0..512 {
                seen[c.class_of(id) as usize - 1] = true;
                assert_eq!(glow(id, Species::Glowcap).to_bits(), c.brightness(id, seconds).to_bits());
                assert_eq!(glow(id, Species::Siphonreed), 1.0);
            }
            assert!(seen.iter().all(|v| *v));
            assert_eq!(fine_glow(Some(off), seconds)(3, Species::Glowcap), 1.0);
            assert_eq!(fine_glow(None, seconds)(3, Species::Glowcap), 1.0);
        }
    }

    /// DIG-PATH-TESTS: the terrain patch against a full pack (`tests/dig_path.rs`).
    mod dig_path;

    /// DIG-512-TESTS: the local pack paths after a patched edit (`tests/dig_512.rs`).
    mod dig_512;

    /// SKY-PLANES-TESTS: the packer's roof and sky notes (`tests/sky_planes_notes.rs`).
    mod sky_planes_notes;

    /// Compare a real 64-pixel plant/terrain crop with the same pixels of the full
    /// projection, crossing the ring seam and moving vertically. This checks both
    /// the widened plant IDs and that target size does not become world circumference.
    #[test]
    fn projected_plant_crop_matches_the_full_world_at_64_pixels() {
        use cubarium_gpu::wgpu_backend::{FrameSource, ReadbackRing};
        let c = Config { width: 8, height: 10, depth: 3, ..Config::default() };
        let cfg = VoxelConfig {
            px_per_voxel: 16, textures: false, vine_tiles: false,
            lighting: Lighting::Flat,
            sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
            ..VoxelConfig::default()
        };
        let base = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
        let mut world = World::empty(c.clone());
        for z in 0..c.depth { for x in 0..c.width {
            set(&mut world, x as i64, 0, z, Material::Bedrock);
            set(&mut world, x as i64, 1, z, Material::Soil);
        }}
        let plants = flora(&world, &[(0, 1, Species::Bloomcrown, 0.3), (7, 1, Species::Umbrellafrond, 0.3)]);
        let fauna = Fauna::new(FaunaConfig::default());
        let mut sink = match VoxelGpuSink::offscreen(&cfg, base, None) {
            Ok(s) => s,
            Err(e) => { eprintln!("no GPU device: {e:#}"); return; }
        };
        assert!(sink.stage_world(&world, &plants, &fauna));
        let mut full = base;
        full.s *= 4; full.rise *= 4; full.base *= 4;
        full.raster_w *= 4; full.raster_h *= 4;
        let mut renderer = sink.projected_renderer(&cfg, full).unwrap();
        let mut ring = ReadbackRing::new(&sink.gpu, renderer.raster_size(), 2).unwrap();
        let mut reference = Vec::new();
        ring.submit_source(&sink.gpu, &mut renderer, (), 0).unwrap();
        ring.drain_source(&sink.gpu, &mut renderer, |_, bytes| reference.extend_from_slice(bytes)).unwrap();
        drop(ring);
        renderer.destroy(&sink.gpu);
        let mut crop = full;
        crop.raster_w = 192; crop.raster_h = 192;
        let mut renderer = sink.projected_renderer(&cfg, crop).unwrap();
        let x = full.raster_w as i32 - 96;
        let y = full.base - 256;
        renderer.set_view_x(x); renderer.set_view_y(y, full.raster_h as u32);
        let y = renderer.view_y();
        let mut ring = ReadbackRing::new(&sink.gpu, renderer.raster_size(), 2).unwrap();
        let mut got = Vec::new();
        ring.submit_source(&sink.gpu, &mut renderer, (), 1).unwrap();
        ring.drain_source(&sink.gpu, &mut renderer, |_, bytes| got.extend_from_slice(bytes)).unwrap();
        drop(ring);
        renderer.destroy(&sink.gpu);
        let mut worst = 0;
        for py in 0..crop.raster_h as i32 { for px in 0..crop.raster_w as i32 {
            let sx = (px + x).rem_euclid(full.raster_w as i32);
            let sy = py + y;
            if !(0..full.raster_h as i32).contains(&sy) { continue; }
            let a = ((sy * full.raster_w as i32 + sx) * 4) as usize;
            let b = ((py * crop.raster_w as i32 + px) * 4) as usize;
            for k in 0..3 { worst = worst.max(reference[a+k].abs_diff(got[b+k])); }
        }}
        assert!(worst <= 2, "cropped world/plant placement differs by {worst} colour codes");
    }

    // The old pack's per-tick style table, for the reference pack.
    type StyleKey = (Style, u8, [Option<u16>; 2], Option<[u32; 4]>);

    /// The GPU slot for a style that has no plant part index to cache under (an animal's),
    /// deduplicated by value against the same table the plants fill.
    fn slot_for_style(style: StyleKey, styles: &mut Vec<StyleKey>, overflow: &mut u64) -> u8 {
        match styles.iter().position(|s| *s == style) {
            Some(at) => at as u8,
            None if styles.len() < MAX_STYLES => {
                styles.push(style);
                (styles.len() - 1) as u8
            }
            None => {
                *overflow += 1;
                0
            }
        }
    }

    /// The GPU slot for one plant part's style, deduplicated by value.
    fn slot_for(
        stands: &Stands,
        species: &SpeciesFaces,
        part: Part,
        styles: &mut Vec<StyleKey>,
        slot_of: &mut Vec<Option<u8>>,
        overflow: &mut u64,
    ) -> u8 {
        let Some(index) = part.style() else { return 0 };
        let index = usize::from(index);
        if slot_of.len() <= index {
            slot_of.resize(index + 1, None);
        }
        if let Some(slot) = slot_of[index] {
            return slot;
        }
        let Some(style) = stands.style(part) else {
            return 0;
        };
        let cell = stands.model_cell(part);
        let faces = cell.map_or([None; 2], |(sp, tag)| species.faces(sp, tag));
        let emit = stands.emission(part).map(|e| emit_key(e, stands.emits_whole(part)));
        let style = (style, role_of(cell.map(|(_, tag)| tag)), faces, emit);
        let slot = match styles.iter().position(|s| *s == style) {
            Some(at) => at as u8,
            None if styles.len() < MAX_STYLES => {
                styles.push(style);
                (styles.len() - 1) as u8
            }
            None => {
                *overflow += 1;
                0
            }
        };
        slot_of[index] = Some(slot);
        slot
    }


    /// The pack as it was before the cheap one: every voxel through the wrapping
    /// accessors, fresh plant and animal grids, the roof walked per column and the atlas
    /// rebuilt, every plane written.
    fn reference(
        view: &VoxelView<'_>,
        flora: &Flora,
        fauna: &Fauna,
        p: &VoxelParams,
        out: VoxelStaging<'_>,
    ) {
        let (w, h, d) = (p.width, p.height, p.depth);
        let mut stands = Stands::empty(w, h, d);
        let mut animals = Animals::empty(w, h, d);
        stands.rebuild(view, flora.view());
        animals.rebuild(view, Some(fauna.view()));
        let (mut styles, mut slot_of, mut overflow) = (Vec::new(), Vec::new(), 0u64);
        let (stands, animals) = (&stands, &animals);
        let beasts = !animals.is_empty();
        let (styles, slot_of, overflow) = (&mut styles, &mut slot_of, &mut overflow);
        roof_into(view, w, h, d, out.roof);
        for z in 0..d {
            for y in 0..h {
                for x in 0..w {
                    let xi = i64::from(x);
                    let m = view.material_at(xi, y, z);
                    let beast = if beasts && !m.is_solid() {
                        animals.at(xi, i64::from(y), z)
                    } else {
                        AnimalPart::None
                    };
                    let (part, glyph, slot) = if m.is_solid() {
                        (PART_NONE, 0, 0)
                    } else if let Some(style) = animals.style(beast) {
                        (
                            PART_ANIMAL_INTERIM,
                            beast.glyph().0,
                            slot_for_style((style, 0, [None; 2], None), styles, overflow),
                        )
                    } else {
                        let p = stands.at(xi, i64::from(y), z);
                        let under = animals.pose_at(xi, i64::from(y), z);
                        match appearance::plant_class(p) {
                            _ if under != 0
                                && (!sleep::is_soft_mark(under)
                                    || appearance::plant_class(p) == PART_NONE) =>
                            {
                                (PART_ANIMAL_INTERIM, 0, 0)
                            }
                            PART_NONE => (PART_NONE, 0, 0),
                            class => {
                                let s = slot_for(
                                    stands,
                                    &SpeciesFaces::default(),
                                    p,
                                    styles,
                                    slot_of,
                                    overflow,
                                );
                                let glyph = appearance::plant_glyph(
                                    p,
                                    !stands.crown_continues(p, xi - 1, y, z),
                                    !stands.crown_continues(p, xi + 1, y, z),
                                );
                                (class, glyph.0, s)
                            }
                        }
                    };
                    let free = view.free_at(xi, y, z) as f32;
                    let pore = if view.config.materials.pore_capacity(m) > 0.0 {
                        view.pore_at(xi, y, z).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    };
                    let mut t = VoxelTexel::pack_built(
                        m as u8,
                        part,
                        glyph,
                        free,
                        free <= cpu::WATER_EPSILON,
                        pore,
                        slot,
                    );
                    if part == PART_ANIMAL_INTERIM {
                        t.0[2] = animals.pose_at(xi, i64::from(y), z);
                    }
                    out.voxels[VoxelStaging::index(w, h, x, y, z)] = t;
                }
            }
        }
        for (slot, (style, role, faces, _)) in styles.iter().enumerate() {
            out.styles[slot] = VoxelStyle::new(style.wood, style.crown, style.heart)
                .with_role(*role)
                .with_faces(*faces);
        }
        out.glyphs.fill(0);
        let used = appearance::atlas_len(p.s, p.rise);
        appearance::write_atlas(p.s, p.rise, &mut out.glyphs[..used]);
    }

    /// One staging buffer's planes, or the images'.
    #[derive(Clone, PartialEq)]
    struct Planes {
        voxels: Vec<VoxelTexel>,
        roof: Vec<u8>,
        styles: Vec<VoxelStyle>,
        glyphs: Vec<u8>,
        poses: cubarium_gpu::voxel::PoseTable,
        emit_curves: [u8; MAX_STYLES],
    }

    impl Planes {
        /// Filled with junk, so a plane a pack should have written and did not shows.
        fn junk(p: &VoxelParams) -> Planes {
            Planes {
                voxels: vec![VoxelTexel([0xAB; 4]); p.voxel_count()],
                roof: vec![0xAB; p.voxel_count()],
                styles: vec![VoxelStyle::new([0.5; 3], [0.5; 3], [0.5; 3]); MAX_STYLES],
                glyphs: vec![0xAB; p.glyph_bytes()],
                poses: cubarium_gpu::voxel::PoseTable::EMPTY,
                emit_curves: [0; MAX_STYLES],
            }
        }

        /// As `VoxelRenderer::stage` hands it over. The flat tier's pack has no sky,
        /// canopy or glow plane.
        fn staging<'a>(
            &'a mut self,
            write: [bool; SLOW_PLANES],
            owed: &'a mut BrickOwed,
            carried: &'a mut Carried,
            styles_key: &'a mut u64,
        ) -> VoxelStaging<'a> {
            *carried = Carried::default();
            VoxelStaging {
                plants: None,
                voxels: &mut self.voxels,
                roof: &mut self.roof,
                styles: &mut self.styles,
                glyphs: &mut self.glyphs,
                sky: &mut [],
                canopy: &mut [],
                glow: &mut [],
                poses: &mut self.poses,
                emit_curves: &mut self.emit_curves,
                write,
                regions: Default::default(),
                owed,
                carried,
                styles_key,
            }
        }
    }

    /// The renderer's side of a pack and an upload, without a device: two buffers
    /// alternating, the owed bricks, and the images holding whatever was copied.
    struct Rig {
        params: VoxelParams,
        packer: Packer,
        slow: SlowPlanes,
        owed: BrickOwed,
        carried: [Carried; 2],
        buffers: [Planes; 2],
        images: Planes,
        ticks: usize,
    }

    impl Rig {
        fn new(c: &Config) -> Rig {
            let cfg = VoxelConfig {
                sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
                ..VoxelConfig::default()
            };
            let proj =
                Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
            let params = params_of(&cfg, proj, true);
            Rig {
                packer: Packer::new(
                    &params,
                    None,
                    false,
                    SpeciesFaces::default(),
                    Emission::OFF,
                ),
                slow: SlowPlanes::new(2),
                owed: BrickOwed::new(c.width, c.height, c.depth),
                carried: Default::default(),
                buffers: [Planes::junk(&params), Planes::junk(&params)],
                images: Planes::junk(&params),
                params,
                ticks: 0,
            }
        }

        /// Pack and upload one tick, and hold the images to the reference pack, each
        /// texel with its style resolved through its own table.
        fn tick(&mut self, world: &World, flora: &Flora, fauna: &Fauna, what: &str) {
            let p = self.params;
            let view = world.view();
            let b = self.ticks % 2;
            self.ticks += 1;
            let keys = self.packer.prepare(&view, flora.view(), fauna.view(), 0.0);
            let write = self.slow.pack(b, keys);
            let mut styles_key = 0;
            self.packer.fill(
                &view,
                p.width,
                p.height,
                p.depth,
                self.buffers[b].staging(write, &mut self.owed, &mut self.carried[b], &mut styles_key),
            );
            self.slow.restamp(b, PLANE_STYLES, styles_key);
            let copy = self.slow.upload(b);
            self.owed.taken(&self.carried[b]);
            let buffer = &self.buffers[b];
            apply_upload(
                &buffer.voxels,
                &self.carried[b],
                p.width,
                p.height,
                p.depth,
                &mut self.images.voxels,
            );
            if copy[PLANE_STYLES] {
                self.images.styles.clone_from(&buffer.styles);
            }
            if copy[PLANE_ROOF] {
                self.images.roof.clone_from(&buffer.roof);
            }
            if copy[PLANE_GLYPHS] {
                self.images.glyphs.clone_from(&buffer.glyphs);
            }

            let mut want = Planes::junk(&p);
            let (mut owed, mut carried, mut key) = (BrickOwed::new(p.width, p.height, p.depth), Carried::default(), 0);
            reference(&view, flora, fauna, &p, want.staging([true; SLOW_PLANES], &mut owed, &mut carried, &mut key));
            // The style a texel draws with, when it draws with one: a faceless animal cell
            // (glyph 0) and a plain voxel read none.
            let style = |t: VoxelTexel, styles: &[VoxelStyle]| {
                let styled = t.part() != PART_NONE && !(t.part() == PART_ANIMAL_INTERIM && t.glyph() == 0);
                styled.then(|| styles[usize::from(t.style())])
            };
            for (i, (got, want_t)) in self.images.voxels.iter().zip(&want.voxels).enumerate() {
                assert!(
                    got.0[..3] == want_t.0[..3]
                        && style(*got, &self.images.styles) == style(*want_t, &want.styles),
                    "{what}: voxel texel {i} is {got:?}, the old pack wrote {want_t:?}"
                );
            }
            assert!(
                self.images.roof == want.roof,
                "{what}: the roof table differs"
            );
            assert!(
                self.images.glyphs == want.glyphs,
                "{what}: the glyph atlas differs"
            );
        }
    }

    fn config() -> Config {
        Config {
            width: 32,
            height: 14,
            depth: 5,
            ..Config::default()
        }
    }

    fn set(world: &mut World, x: i64, y: u32, z: u32, material: Material) {
        world.apply(Command::SetMaterial { x, y, z, material });
    }

    /// Terrain, a roof, standing water, pore water, two stands (one across the seam) and
    /// a grazer — the small world `tests/gpu_voxel.rs` draws on both renderers.
    fn world(c: &Config) -> World {
        let mut world = World::empty(c.clone());
        let v = c.voxel_volume();
        for z in 0..c.depth {
            for x in 0..i64::from(c.width) {
                set(&mut world, x, 0, z, Material::Bedrock);
                set(&mut world, x, 1, z, Material::Rock);
                set(&mut world, x, 2, z, Material::Soil);
                if (8..20).contains(&x) {
                    for y in 3..=3 + z {
                        set(&mut world, x, y, z, Material::Soil);
                    }
                }
            }
        }
        for x in 22..28i64 {
            set(&mut world, x, 9, 0, Material::Rock);
            set(&mut world, x, 9, 1, Material::Rock);
        }
        for z in 0..c.depth {
            for x in -2..6i64 {
                for y in 3..5u32 {
                    world.apply(Command::AddWater {
                        x,
                        y,
                        z,
                        volume_m3: v,
                    });
                }
            }
        }
        world.apply(Command::AddWater {
            x: 24,
            y: 8,
            z: 1,
            volume_m3: v * 0.25,
        });
        for x in 8..20i64 {
            world.apply(Command::AddWater {
                x,
                y: 2,
                z: 2,
                volume_m3: v * 0.2,
            });
        }
        world
    }

    fn flora(world: &World, stands: &[(i64, u32, Species, f64)]) -> Flora {
        let mut flora = Flora::new(FloraConfig::default());
        for &(x, z, species, of_max) in stands {
            let wood = flora.config().species(species).wood_max * of_max;
            assert!(
                flora.apply(
                    world,
                    FloraCommand::Seed {
                        x,
                        z,
                        species,
                        wood
                    }
                ),
                "a support face for the stand at ({x}, {z})"
            );
        }
        flora
    }

    fn grazer(world: &World, x: i64, z: u32) -> Fauna {
        let mut fauna = Fauna::new(FaunaConfig::default());
        assert!(
            fauna.apply(
                world,
                FaunaCommand::IntroduceFounder {
                    x,
                    z,
                    founder: cubarium_voxel_fauna::Founder::Browser,
                    stores: cubarium_voxel_fauna::StartingStores::FULL,
                    heading_rad: 0.0,
                }
            ),
            "a support face for the grazer at ({x}, {z})"
        );
        fauna
    }

    /// The same packer, tick after tick, against the old pack run fresh each time: a
    /// terrain edit, a moved animal, a stand that grows and one that dies all have to
    /// leave nothing of the tick before behind.

    /// `[light] fog_motion` and its numbers reach the renderer's params as written.
    #[test]
    fn the_fog_motion_trial_reaches_the_renderer() {
        let cfg: VoxelConfig =
            toml::from_str("[light]\nfog_motion = \"deep\"\nfog_breath = 0.3\nfog_breath_s = 25.0\nfog_flow = 0.8\n")
                .unwrap();
        let proj = Projection::new(cfg.tilt_degrees, 6, cfg.raster_height, &cfg.sim.world).unwrap();
        let m = params_of(&cfg, proj, true).fog_motion;
        assert_eq!(m.mode, cubarium_gpu::weather::FogMode::Deep);
        assert_eq!((m.breath, m.breath_s, m.flow), (0.3, 25.0, 0.8));
        assert!(toml::from_str::<VoxelConfig>("[light]\nfog_motion = \"swirling\"\n").is_err());
    }

    #[test]
    fn the_cheap_pack_writes_the_texels_the_old_pack_wrote() {
        let c = config();
        let mut rig = Rig::new(&c);
        let mut world = world(&c);
        let stands = [
            (14i64, 2u32, Species::Bloomcrown, 1.0),
            (1, 1, Species::Umbrellafrond, 1.0),
            (26, 3, Species::Umbrellafrond, 0.4),
        ];
        let mut plants = flora(&world, &stands);
        let mut beast = grazer(&world, 4, 1);
        rig.tick(&world, &plants, &beast, "the fixture");
        rig.tick(
            &world,
            &plants,
            &beast,
            "the fixture again, into the other buffer",
        );
        rig.tick(&world, &plants, &beast, "the fixture a third time");

        // A terrain edit: a shelf over the pool, which moves the roof under it.
        for x in 0..4 {
            set(&mut world, x, 11, 2, Material::Rock);
        }
        rig.tick(&world, &plants, &beast, "after a shelf is added");
        rig.tick(&world, &plants, &beast, "after a shelf, the other buffer");
        set(&mut world, 24, 9, 0, Material::Air);
        rig.tick(&world, &plants, &beast, "after a roof cell is dug out");

        beast = grazer(&world, 29, 3);
        rig.tick(&world, &plants, &beast, "after the grazer moves");
        beast = grazer(&world, 31, 0);
        rig.tick(
            &world,
            &plants,
            &beast,
            "after the grazer moves onto the seam",
        );

        let mut grown = stands;
        grown[2].3 = 1.0;
        plants = flora(&world, &grown);
        rig.tick(&world, &plants, &beast, "after a stand grows");
        assert!(plants.apply(&world, FloraCommand::Clear { x: 1, z: 1 }));
        rig.tick(&world, &plants, &beast, "after the stand on the seam dies");
        let none = Fauna::new(FaunaConfig::default());
        rig.tick(&world, &plants, &none, "after the grazer is gone");
        rig.tick(
            &world,
            &Flora::new(FloraConfig::default()),
            &none,
            "with nothing living",
        );
    }

    /// Two worlds can share a terrain version — the empty founding world and the first
    /// real one both start at zero — so the roof cache cannot trust the version alone.
    #[test]
    fn a_different_world_at_the_same_terrain_version_gets_its_own_roof() {
        let c = config();
        let mut rig = Rig::new(&c);
        let (mut a, mut b) = (World::empty(c.clone()), World::empty(c.clone()));
        set(&mut a, 3, 8, 1, Material::Rock);
        set(&mut b, 9, 5, 2, Material::Rock);
        assert_eq!(a.terrain_version(), b.terrain_version());
        let (flora, fauna) = (
            Flora::new(FloraConfig::default()),
            Fauna::new(FaunaConfig::default()),
        );
        rig.tick(&a, &flora, &fauna, "world a");
        rig.tick(&b, &flora, &fauna, "world b at a's terrain version");
        rig.tick(&b, &flora, &fauna, "world b, the other buffer");
    }

    /// `vine_tiles` is off by default. With `textures` off and `vine_tiles` on, only the
    /// vine's tiles load: the vine draws as the tile layer (the packer leaves it out of the
    /// stands' cells) while no face slot is filled, so terrain draws as the plain path.
    #[test]
    fn vine_tiles_load_the_vine_alone() {
        use crate::voxel::textures::{Image, write_png};
        assert!(!VoxelConfig::default().vine_tiles);
        let root = std::env::temp_dir().join(format!("cubarium-vine-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let solid = |c: [u8; 4]| Image {
            w: 48,
            h: 48,
            rgba: c.repeat(48 * 48),
        };
        write_png(&root.join("masters/rock-side-0.png"), &solid([100, 100, 100, 255])).unwrap();
        write_png(&root.join("masters/vine/vine-full-5.png"), &solid([0, 200, 0, 255])).unwrap();
        let c = Config::default();
        let cfg = VoxelConfig {
            sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
            textures_dir: root.clone(),
            vine_tiles: true,
            ..VoxelConfig::default()
        };
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
        let params = params_of(&cfg, proj, true);
        let atlas = load_textures(&cfg, None, &params);
        assert!(atlas.vine_on, "the vine is the tile layer");
        assert_eq!(atlas.mask(), 0, "no face texture: terrain draws plain");
        let packer = Packer::new(&params, None, atlas.vine_on, SpeciesFaces::of(&atlas), Emission::OFF);
        assert!(packer.vine_tiles);
        // Both off: nothing loads; textures on: the faces load as before.
        let plain = load_textures(&VoxelConfig { vine_tiles: false, ..cfg.clone() }, None, &params);
        assert!(!plain.vine_on && plain.mask() == 0);
        let full = load_textures(&VoxelConfig { textures: true, ..cfg.clone() }, None, &params);
        assert!(full.vine_on && full.mask() != 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    // ---- the change-only pack against the full pack ----

    /// An oracle on the fixture world: the flat tier with the stands' plain vine cells, or
    /// the lit tier with the vine's tile layer, emission and a running candle.
    fn oracle(c: &Config, lit: bool) -> PackOracle {
        oracle_with(c, lit, None)
    }

    /// The repository's baked plant and animal models.
    fn models(c: &Config) -> Arc<ModelLibrary> {
        let root = crate::manifest_dir().join("../../assets/voxel-models");
        Arc::new(ModelLibrary::load(&root, c.voxel_m).expect("the baked models"))
    }

    fn oracle_with(c: &Config, lit: bool, models: Option<Arc<ModelLibrary>>) -> PackOracle {
        let mut cfg = VoxelConfig {
            sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
            lighting: if lit { Lighting::Lit } else { Lighting::Flat },
            ..VoxelConfig::default()
        };
        cfg.light.candle_min = 0.25;
        cfg.light.candle_period_s = 2.0;
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
        let params = params_of(&cfg, proj, true);
        let emission = if lit { Emission::of(&cfg) } else { Emission::OFF };
        PackOracle::new(params, models, lit, SpeciesFaces::default(), emission)
    }

    /// Wait out both packs' first sky planes, so the lit tier's comparison is whole.
    fn settle(o: &mut PackOracle, world: &World, flora: &Flora, fauna: &Fauna) {
        for _ in 0..400 {
            o.tick(&world.view(), flora.view(), fauna.view(), 0.0, Frame::Now)
                .unwrap_or_else(|e| panic!("settling: {e}"));
            if !o.light_pending() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the sky planes never arrived");
    }

    fn site(world: &World, x: i64, z: u32) -> cubarium_voxel_flora::Site {
        let v = world.view();
        let y = (0..v.config.height)
            .rev()
            .find(|&y| v.material_at(x, y, z).is_solid())
            .expect("a column with ground");
        cubarium_voxel_flora::Site {
            x: x.rem_euclid(i64::from(v.config.width)) as u32,
            y,
            z,
        }
    }

    fn seed(flora: &mut Flora, world: &World, x: i64, z: u32, species: Species, of_max: f64) {
        let wood = flora.config().species(species).wood_max * of_max;
        assert!(
            flora.apply(world, FloraCommand::Seed { x, z, species, wood }),
            "a support face for the {species:?} at ({x}, {z})"
        );
    }

    fn vine_face(x: u32, y: u32, z: u32, spur: cubarium_voxel_flora::SpurPhase) -> FaceDraw {
        FaceDraw {
            face: cubarium_voxel_flora::Face::new(x, y, z, cubarium_voxel_flora::FaceDir::NegX),
            owner: 1,
            leafiness: 0.9,
            rooted: false,
            dormant: false,
            spur,
        }
    }

    /// The scripted sequence, both tiers: after **every** tick the change-only pack draws
    /// what the full pack draws. An animal walks; a stand is born, grows a stage and dies;
    /// a carcass appears and decays to remains; the vine spreads a face and flowers; a
    /// shower falls and the water flows; the terrain is edited; a glowcap appears and dies;
    /// and the plants live their own lives (`Flora::step`) throughout.
    fn scripted(lit: bool, baked: bool) {
        use cubarium_voxel_flora::SpurPhase;
        let c = config();
        let mut o = oracle_with(&c, lit, baked.then(|| models(&c)));
        let mut world = world(&c);
        // A turf under the frond's crown, whose canopy moves when the frond goes.
        let mut plants = flora(
            &world,
            &[
                (1, 1, Species::Umbrellafrond, 1.0),
                (2, 1, Species::Springturf, 1.0),
                (26, 3, Species::Umbrellafrond, 0.4),
            ],
        );
        let mut beast = grazer(&world, 3, 1);
        settle(&mut o, &world, &plants, &beast);
        let tier = if lit { "lit" } else { "flat" };
        let v = c.voxel_volume();
        // REMAINS: the dead body (organic it died with, left), laid on each new animal layer.
        let mut dead: Option<(f64, f64)> = None;
        for t in 0..72u32 {
            match t {
                4 => seed(&mut plants, &world, 14, 2, Species::Bloomcrown, 0.3),
                8 => o.set_cover_draws(Some(vec![vine_face(8, 3, 1, SpurPhase::Bare)])),
                12 => seed(&mut plants, &world, 22, 4, Species::Glowcap, 0.6),
                14 => dead = Some((1.0, 0.8)),
                18 => o.set_cover_draws(Some(vec![
                    vine_face(8, 3, 1, SpurPhase::Bare),
                    vine_face(8, 4, 1, SpurPhase::Bare),
                ])),
                // A second frond born beside the first: one canopy, if their styles agree.
                20 => seed(&mut plants, &world, 29, 3, Species::Umbrellafrond, 0.9),
                24 => {
                    assert!(plants.apply(&world, FloraCommand::Clear { x: 14, z: 2 }));
                    seed(&mut plants, &world, 14, 2, Species::Bloomcrown, 1.0);
                }
                28 => o.set_cover_draws(Some(vec![
                    vine_face(8, 3, 1, SpurPhase::Bare),
                    vine_face(8, 4, 1, SpurPhase::Flower),
                ])),
                30 => {
                    for x in 0..4 {
                        set(&mut world, x, 11, 2, Material::Rock);
                    }
                }
                // The vine loses its first face.
                38 => o.set_cover_draws(Some(vec![vine_face(8, 4, 1, SpurPhase::Flower)])),
                // The frond over the turf dies.
                56 => assert!(plants.apply(&world, FloraCommand::Clear { x: 1, z: 1 })),
                // Decayed: what is left now under the remains fraction of the body.
                34 => dead = Some((40.0, 0.8)),
                44 => assert!(plants.apply(&world, FloraCommand::Clear { x: 14, z: 2 })),
                50 => {
                    // The glowcap dies now, if its own life has not ended it already.
                    let _ = plants.apply(&world, FloraCommand::Clear { x: 22, z: 4 });
                }
                _ => {}
            }
            // A shower over the pool and the bump, then the water's own step.
            if (10..40).contains(&t) {
                for x in [2i64, 10, 16] {
                    world.apply(Command::AddWater { x, y: 12, z: t % c.depth, volume_m3: v * 0.3 });
                }
            }
            world.step_with(1);
            plants.step(&mut world);
            // The grazer walks a voxel every other tick.
            beast = grazer(&world, 3 + i64::from(t / 2), 1);
            if let Some((organic, left)) = dead {
                let at = site(&world, 18, 4);
                let id = beast.lay_remains(at, cubarium_voxel_fauna::Founder::ALL[0], organic, 0.0, world.config().voxel_m).expect("a body");
                cubarium_voxel_fauna::ecs::colony_lane(beast.ecs_mut(), |l| l.take_remains(id, organic - left));
            }
            let candle_s = f64::from(t) * 0.05;
            o.tick(&world.view(), plants.view(), beast.view(), candle_s, Frame::Now)
                .unwrap_or_else(|e| panic!("{tier}, scripted tick {t}: {e}"));
        }
    }

    #[test]
    fn the_change_only_pack_draws_what_the_full_pack_draws_flat() {
        scripted(false, false);
    }

    #[test]
    fn the_change_only_pack_draws_what_the_full_pack_draws_lit() {
        scripted(true, false);
    }

    #[test]
    fn the_change_only_pack_draws_what_the_full_pack_draws_flat_with_models() {
        scripted(false, true);
    }

    #[test]
    fn the_change_only_pack_draws_what_the_full_pack_draws_lit_with_models() {
        scripted(true, true);
    }

    /// The staging ring: a pack overwritten before any frame took it, a frame still on the
    /// GPU while the next tick packs into the other buffer, and a frame displaced before
    /// it ran — after each upload the images hold exactly that pack, and it draws what the
    /// full pack draws.
    #[test]
    fn every_buffer_uploads_what_it_owes_through_skips_and_displacements() {
        let c = config();
        let mut o = oracle(&c, false);
        let mut world = world(&c);
        let mut plants = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0), (1, 1, Species::Umbrellafrond, 1.0)]);
        let frames = [
            Frame::Now,
            Frame::Unrecorded,
            Frame::Unrecorded,
            Frame::Now,
            Frame::InFlight,
            Frame::InFlight,
            Frame::Now,
            Frame::InFlight,
            Frame::Now,
            Frame::InFlight,
            Frame::Unrecorded,
            Frame::Now,
        ];
        let v = c.voxel_volume();
        for (t, &frame) in frames.iter().enumerate() {
            world.apply(Command::AddWater { x: 3 + t as i64, y: 10, z: 2, volume_m3: v * 0.5 });
            world.step_with(1);
            plants.step(&mut world);
            let beast = grazer(&world, 2 + t as i64, 1);
            o.tick(&world.view(), plants.view(), beast.view(), 0.0, frame)
                .unwrap_or_else(|e| panic!("tick {t} ({frame:?}): {e}"));
            if t == 7 || t == 9 {
                // The frame just recorded is displaced before it runs.
                o.discard();
            }
        }
    }

    /// Plants living their lives churn styles every tick: hundreds more over time than
    /// the table holds, a few at once. No slot runs out, and a slot freed and taken by a
    /// new style leaves no texel drawing the old one (the oracle sees every texel).
    #[test]
    fn styles_churning_over_time_never_exhaust_the_table_or_leave_a_stale_texel() {
        let c = config();
        let mut o = oracle(&c, false);
        let mut world = world(&c);
        let stands = [
            (1i64, 1u32, Species::Umbrellafrond, 0.5),
            (12, 1, Species::Bloomcrown, 0.5),
            (16, 4, Species::Bloomcrown, 0.8),
            (24, 3, Species::Umbrellafrond, 0.4),
            (29, 0, Species::Umbrellafrond, 0.7),
        ];
        let mut plants = flora(&world, &stands);
        let none = Fauna::new(FaunaConfig::default());
        for t in 0..400 {
            world.step_with(1);
            plants.step(&mut world);
            o.tick(&world.view(), plants.view(), none.view(), 0.0, Frame::Now)
                .unwrap_or_else(|e| panic!("tick {t}: {e}"));
        }
        assert!(
            o.styles_made() > MAX_STYLES as u64,
            "the plants churned only {} styles",
            o.styles_made()
        );
    }

    /// A tick where nothing changed uploads nothing: no brick and no plane.
    #[test]
    fn a_tick_where_nothing_changed_uploads_nothing() {
        let c = config();
        let mut o = oracle(&c, false);
        let world = world(&c);
        let plants = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0)]);
        let beast = grazer(&world, 4, 1);
        let tick = |o: &mut PackOracle| {
            o.tick(&world.view(), plants.view(), beast.view(), 0.0, Frame::Now).unwrap()
        };
        let first = tick(&mut o);
        assert_eq!(first.bricks, None, "the first pack carries the whole volume");
        tick(&mut o);
        let still = tick(&mut o);
        assert_eq!(still.bricks, Some(0), "nothing changed, no brick");
        assert_eq!(still.copied, [false; SLOW_PLANES], "and no plane");
    }

    /// **RB-UNTANGLE (Astra flaw 4): a pack says why a texel changed.** Only a change of a
    /// cell's mesh class (terrain, or a stamped part) is a shape change; water poured on the
    /// ground changes texels and no class. Worked by hand: water added at (12, 6, 3), an air
    /// cell over the soil step (soil reaches y = 3 + z = 6 only at z = 3; y 7 is air), changes
    /// that cell's water byte and its class stays 0; rock set at (24, 12, 3) (air: the roof is
    /// at y 9, z 0..2) makes it terrain, so its 8³ brick, and that brick alone, is a shape
    /// change. Rejects water marked as shape, a terrain edit not marked, or a mark elsewhere.
    #[test]
    fn a_water_change_is_no_shape_change_and_a_terrain_edit_is() {
        let c = config();
        let mut rig = Rig::new(&c);
        let mut world = world(&c);
        let flora = Flora::new(FloraConfig::default());
        let fauna = Fauna::new(FaunaConfig::default());
        rig.tick(&world, &flora, &fauna, "first");
        assert!(rig.packer.delta.last_full, "the first pack is full");
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Whole, "a full pack may change every class");
        rig.tick(&world, &flora, &fauna, "still");
        assert!(rig.packer.delta.shape.is_empty(), "nothing moved, no shape: {:?}", rig.packer.delta.shape);
        world.apply(Command::AddWater { x: 12, y: 7, z: 3, volume_m3: c.voxel_volume() });
        rig.tick(&world, &flora, &fauna, "water");
        assert!(!rig.packer.delta.last_full, "a water change packs change-only");
        assert!(!rig.packer.delta.changed.is_empty(), "the water changed some texel");
        assert!(rig.packer.delta.shape.is_empty(), "water alone is no shape change: {:?}", rig.packer.delta.shape);
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Nothing, "nothing for the core's meshes");
        set(&mut world, 24, 12, 3, Material::Rock);
        rig.tick(&world, &flora, &fauna, "rock");
        let brick = cubarium_gpu::voxel::brick_of(c.width, c.height, 24, 12, 3);
        assert_eq!(rig.packer.delta.shape, vec![brick], "the new rock's brick alone is a shape change");
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Bricks(vec![brick]));
    }

    /// **RB-UNTANGLE-2 (Astra P2.6): a shape mark retires with the pack that made it.** A sink
    /// packing for itself (no pack thread): rock set at (24, 12, 3) (air before) is a shape
    /// change in its brick; the core takes it. Then water alone is poured at
    /// (12, 7, 3) and packed: the core is handed no shape at all, not the dig's brick again;
    /// and a pack where nothing moved hands nothing either. Rejects old shape marks reissued by
    /// later packs (every region ever dug reclassed on every appearance change).
    #[test]
    fn a_dig_s_shape_mark_is_not_reissued_by_a_later_water_pack() {
        let c = config();
        let mut rig = Rig::new(&c);
        let mut world = world(&c);
        let flora = Flora::new(FloraConfig::default());
        let fauna = Fauna::new(FaunaConfig::default());
        rig.tick(&world, &flora, &fauna, "first");
        let _ = rig.packer.take_core_shape();
        set(&mut world, 24, 12, 3, Material::Rock);
        rig.tick(&world, &flora, &fauna, "dig");
        let brick = cubarium_gpu::voxel::brick_of(c.width, c.height, 24, 12, 3);
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Bricks(vec![brick]), "the edit's brick");
        world.apply(Command::AddWater { x: 12, y: 7, z: 3, volume_m3: c.voxel_volume() });
        rig.tick(&world, &flora, &fauna, "water");
        assert!(!rig.packer.delta.changed.is_empty(), "the water changed some texel");
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Nothing, "the dig's mark came back with the water's pack");
        assert!(rig.packer.delta.shape.is_empty(), "this pack's own shape list kept the old brick");
        rig.tick(&world, &flora, &fauna, "still");
        assert_eq!(rig.packer.take_core_shape(), CoreShape::Nothing, "a still pack reissued a mark");
    }

    /// A frame displaced after a newer pack was made, in the order the presenters make it:
    /// record A, pack B, displace A, record, run. Nothing either pack changed is lost —
    /// first with A carrying bricks, then with A the first pack, carrying the whole volume.
    #[test]
    fn a_displaced_frame_and_a_newer_pack_lose_no_change() {
        let c = config();
        let v = c.voxel_volume();
        for a_whole in [true, false] {
            let mut o = oracle(&c, false);
            let mut world = world(&c);
            let plants = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0)]);
            let tick = |o: &mut PackOracle, world: &mut World, x: i64| {
                world.apply(Command::AddWater { x, y: 10, z: 2, volume_m3: v * 0.5 });
                world.step_with(1);
                let beast = grazer(world, x, 1);
                o.pack(&world.view(), plants.view(), beast.view(), 0.0).unwrap().expect("a buffer");
            };
            if !a_whole {
                tick(&mut o, &mut world, 2);
                o.record();
                o.retire();
            }
            tick(&mut o, &mut world, 4); // A
            o.record();
            tick(&mut o, &mut world, 6); // B, into the other buffer
            o.discard(); // A never runs
            o.record();
            o.retire();
            o.check_images().unwrap_or_else(|e| panic!("A whole: {a_whole}: {e}"));
            // The next pack carries what A owed.
            tick(&mut o, &mut world, 8);
            o.record();
            o.retire();
            o.check_images().unwrap_or_else(|e| panic!("A whole: {a_whole}, the pack after: {e}"));
        }
    }

    /// Every interleaving the presenters can make — packs refused while both buffers are
    /// read, frames recorded, run and displaced in any legal order — through a scripted
    /// world's life: the images always hold the latest pack outside the owed bricks.
    #[test]
    fn random_frame_orders_never_lose_a_change() {
        let c = config();
        let v = c.voxel_volume();
        for seed in [0x9e37_79b9_7f4a_7c15u64, 0x2545_f491_4f6c_dd1d, 7] {
            let mut rng = seed;
            let mut o = oracle(&c, false);
            let mut world = world(&c);
            let mut plants = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0), (1, 1, Species::Umbrellafrond, 1.0)]);
            for t in 0..300u32 {
                if t % 5 == 0 {
                    world.apply(Command::AddWater { x: i64::from(t % 30), y: 10, z: t % c.depth, volume_m3: v * 0.5 });
                }
                world.step_with(1);
                plants.step(&mut world);
                let beast = grazer(&world, 2 + i64::from(t / 3 % 28), 1);
                o.tick_random(&world.view(), plants.view(), beast.view(), 0.0, &mut rng)
                    .unwrap_or_else(|e| panic!("seed {seed:#x}, tick {t}: {e}"));
            }
        }
    }

    /// More styles at once than the table holds: the texels that overflowed draw with slot
    /// 0 for now, and once slots are free again they take their own style at the next
    /// tick, though nothing about their cells changed.
    #[test]
    fn overflowed_texels_take_their_own_style_once_slots_free() {
        let c = config();
        let mut o = oracle(&c, false);
        let world = world(&c);
        let none = Fauna::new(FaunaConfig::default());
        let first = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0)]);
        o.tick(&world.view(), first.view(), none.view(), 0.0, Frame::Now).unwrap();
        // Every free slot taken by a style no texel draws with.
        let held = o.fill_palette();
        let both = flora(&world, &[(14, 2, Species::Bloomcrown, 1.0), (1, 1, Species::Umbrellafrond, 1.0)]);
        assert!(
            o.tick(&world.view(), both.view(), none.view(), 0.0, Frame::Now).is_err(),
            "the new stand overflowed the table"
        );
        o.empty_palette(held);
        // Nothing moves; the overflowed texels resolve to their own style all the same.
        o.tick(&world.view(), both.view(), none.view(), 0.0, Frame::Now)
            .unwrap_or_else(|e| panic!("after slots freed: {e}"));
        o.tick(&world.view(), both.view(), none.view(), 0.0, Frame::Now)
            .unwrap_or_else(|e| panic!("a tick later: {e}"));
    }

    // ---- H3: a pack of a snapshot against a pack of the live world ----

    /// One packer's side of the comparison: its buffer, owed bricks and carry.
    struct Side {
        packer: Packer,
        planes: Planes,
        owed: BrickOwed,
        carried: Carried,
    }

    impl Side {
        fn new(c: &Config, models: Option<Arc<ModelLibrary>>, figures: bool) -> Side {
            let cfg = VoxelConfig {
                sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
                ..VoxelConfig::default()
            };
            let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
            let params = params_of(&cfg, proj, true);
            let mut packer = Packer::new(&params, models, false, SpeciesFaces::default(), Emission::OFF);
            packer.figures = figures;
            Side {
                packer,
                planes: Planes::junk(&params),
                owed: BrickOwed::new(c.width, c.height, c.depth),
                carried: Carried::default(),
            }
        }

        fn pack(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, hint: Hint<'_>) {
            let c = view.config;
            self.packer.prepare_with(view, flora, fauna, 0.0, hint);
            let mut key = 0;
            let out = self.planes.staging([true; SLOW_PLANES], &mut self.owed, &mut self.carried, &mut key);
            self.packer.fill_with(view, c.width, c.height, c.depth, out, hint);
        }
    }

    /// Every texel of `a` and `b` as the shader resolves it; `water_only` compares only
    /// the free-water byte (a sweep's pore water may trail).
    fn same_texels(a: &Packer, b: &Packer, what: &str, water_only: bool) {
        for i in 0..a.master().len() {
            if water_only {
                assert_eq!(a.master()[i].0[1], b.master()[i].0[1], "{what}: texel {i}'s free water");
            } else {
                assert_eq!(a.resolved(i), b.resolved(i), "{what}: texel {i}");
            }
        }
    }

    /// The scripted world, packed live by one packer and through snapshots (copied, taken
    /// into a mirror, packed from its views) by another: the two draw the same texels after
    /// every tick. RB-PACK: whatever `pore_sweep` says (the knob is no longer read: the
    /// snapshot carries the bricks the soil's journal names), pore water included.
    fn snapshot_against_live(sweep: u32, models: bool, figures: bool) {
        let c = config();
        let lib = models.then(|| super::tests::models(&c));
        let (mut live, mut snapped) = (Side::new(&c, lib.clone(), figures), Side::new(&c, lib, figures));
        let mut copier = snapshot::SnapshotCopier::new(sweep);
        let mut mirror = Mirror::default();
        let mut snap = PackSnapshot::default();
        let mut world = world(&c);
        let mut plants = flora(&world, &[(1, 1, Species::Umbrellafrond, 1.0), (26, 3, Species::Umbrellafrond, 0.4)]);
        let mut beast = grazer(&world, 3, 1);
        let v = c.voxel_volume();
        let mut pack_both = |world: &World, plants: &Flora, beast: &Fauna, what: &str, water_only: bool| {
            live.pack(&world.view(), plants.view(), beast.view(), Hint::default());
            copier.fill(&world.view(), plants.view(), beast.view(), &mut snap);
            mirror.apply(&mut snap);
            {
                let (view, flora, fauna) = mirror.views(&snap);
                snapped.pack(&view, flora, fauna, mirror.hint(&snap));
            }
            mirror.packed();
            same_texels(&live.packer, &snapped.packer, what, water_only);
        };
        for t in 0..48u32 {
            match t {
                6 => seed(&mut plants, &world, 14, 2, Species::Bloomcrown, 0.6),
                20 => {
                    for x in 0..4 {
                        set(&mut world, x, 11, 2, Material::Rock);
                    }
                }
                30 => assert!(plants.apply(&world, FloraCommand::Clear { x: 1, z: 1 })),
                _ => {}
            }
            if (8..30).contains(&t) {
                for x in [2i64, 10, 16] {
                    world.apply(Command::AddWater { x, y: 12, z: t % c.depth, volume_m3: v * 0.3 });
                }
            }
            world.step_with(1);
            plants.step(&mut world);
            beast = grazer(&world, 3 + i64::from(t / 2), 1);
            let what = format!("sweep {sweep}, tick {t}");
            pack_both(&world, &plants, &beast, &what, false);
        }
        // The world standing still changes nothing.
        for k in 0..sweep {
            pack_both(&world, &plants, &beast, &format!("sweep {sweep}, standing {k}"), false);
        }
    }

    /// DIG-PATH: digs and fills (soil, rock, a pit under a plant, a new porous run) patched
    /// where the record says the terrain moved, live and through snapshots, draw what a
    /// packer that packs every terrain edit in full draws, roof table included; and the
    /// patch is what ran.
    #[test]
    fn a_patched_terrain_edit_draws_what_a_full_pack_draws() {
        let c = config();
        let (mut whole, mut live, mut snapped) = (Side::new(&c, None, false), Side::new(&c, None, false), Side::new(&c, None, false));
        whole.packer.terrain_patch = false;
        let mut copier = snapshot::SnapshotCopier::new(1);
        let mut mirror = Mirror::default();
        let mut snap = PackSnapshot::default();
        let mut world = world(&c);
        let mut plants = flora(&world, &[(1, 1, Species::Umbrellafrond, 1.0), (12, 3, Species::Umbrellafrond, 0.6)]);
        let beast = grazer(&world, 20, 1);
        for t in 0..12u32 {
            let edited = match t {
                3 => {
                    for x in 10..14 {
                        set(&mut world, x, 5, 3, Material::Air);
                        set(&mut world, x, 4, 3, Material::Air);
                    }
                    true
                }
                5 => {
                    set(&mut world, 1, 2, 1, Material::Air);
                    set(&mut world, 30, 1, 4, Material::Air);
                    true
                }
                7 => {
                    for x in 24..27 {
                        set(&mut world, x, 3, 0, Material::Soil);
                    }
                    set(&mut world, 9, 4, 2, Material::Rock);
                    true
                }
                _ => false,
            };
            world.step_with(1);
            plants.step(&mut world);
            whole.pack(&world.view(), plants.view(), beast.view(), Hint::default());
            live.pack(&world.view(), plants.view(), beast.view(), Hint::default());
            copier.fill(&world.view(), plants.view(), beast.view(), &mut snap);
            mirror.apply(&mut snap);
            {
                let (view, flora, fauna) = mirror.views(&snap);
                snapped.pack(&view, flora, fauna, mirror.hint(&snap));
            }
            mirror.packed();
            let what = format!("tick {t}");
            if edited {
                assert!(live.packer.last_terrain.patched, "{what}: the live pack did not patch the edit");
                assert!(snapped.packer.last_terrain.patched, "{what}: the snapshot pack did not patch the edit");
                assert!(!whole.packer.last_terrain.patched, "{what}: the switch off still patched");
            }
            same_texels(&whole.packer, &live.packer, &format!("{what}, live"), false);
            same_texels(&whole.packer, &snapped.packer, &format!("{what}, snapshot"), false);
            assert!(whole.packer.roof == live.packer.roof && whole.packer.roof == snapped.packer.roof, "{what}: the roof table differs");
            // The pore bytes the change-only packer holds per column are what reading every
            // column now gives (an edit relays a column's soil).
            let (held, at) = (live.packer.delta.pore_segs.clone(), live.packer.delta.pore_at.clone());
            let mut fresh = Delta::default();
            fresh.pore_rebuild(&world.view());
            assert!(held == fresh.pore_segs && at == fresh.pore_at, "{what}: the held pore bytes differ from the soil's");
        }
    }

    #[test]
    fn a_pack_of_a_snapshot_draws_what_a_pack_of_the_world_draws() {
        snapshot_against_live(1, false, false);
    }

    #[test]
    fn shared_snapshot_terrain_skips_compare_and_a_new_allocation_is_checked() {
        let c = config();
        let world = world(&c);
        let flora = flora(&world, &[]);
        let fauna = Fauna::new(FaunaConfig::default());
        let mut side = Side::new(&c, None, false);
        let mut copier = snapshot::SnapshotCopier::new(1);
        let mut snap = PackSnapshot::default();
        let mut mirror = Mirror::default();
        let mut pack = |copier: &mut snapshot::SnapshotCopier| {
            copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
            mirror.apply(&mut snap);
            let (v, f, a) = mirror.views(&snap);
            side.pack(&v, f, a, mirror.hint(&snap));
            mirror.packed();
            side.packer.terrain_compares
        };
        let first = pack(&mut copier);
        assert_eq!(pack(&mut copier), first, "unchanged Arc needs no grid compare");
        assert!(pack(&mut snapshot::SnapshotCopier::new(1)) > first,
            "another allocation at the same version must be checked");
    }

    #[test]
    fn a_pack_of_a_snapshot_draws_what_a_pack_of_the_world_draws_with_stamped_models() {
        snapshot_against_live(1, true, false);
    }

    #[test]
    fn a_pack_of_a_snapshot_draws_what_a_pack_of_the_world_draws_with_model_figures() {
        snapshot_against_live(1, true, true);
    }

    /// Was: a swept snapshot keeps free water current and catches up on pore water. The
    /// requirement now: a snapshot's pack draws every texel as the live pack does every
    /// tick, whatever the sweep knob says.
    #[test]
    fn a_swept_snapshot_keeps_free_water_current_and_catches_up_on_pore_water() {
        snapshot_against_live(4, false, false);
        snapshot_against_live(7, true, false);
    }

    /// A snapshot filled again before any mirror took it in keeps every change it carried
    /// (was: keeps the pore windows it carried): the mirror's pack after five fills, only
    /// the last taken in, draws what a live pack of the world draws.
    #[test]
    fn a_snapshot_refilled_before_it_is_taken_loses_no_pore_window() {
        let c = config();
        let mut world = world(&c);
        let (plants, beast) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
        let (mut live, mut snapped) = (Side::new(&c, None, false), Side::new(&c, None, false));
        let mut copier = snapshot::SnapshotCopier::new(5);
        let mut snap = PackSnapshot::default();
        let mut mirror = Mirror::default();
        let take = |snapped: &mut Side, mirror: &mut Mirror, snap: &mut PackSnapshot| {
            mirror.apply(snap);
            {
                let (view, flora, fauna) = mirror.views(snap);
                snapped.pack(&view, flora, fauna, mirror.hint(snap));
            }
            mirror.packed();
        };
        // The first fill is whole; take it in.
        copier.fill(&world.view(), plants.view(), beast.view(), &mut snap);
        take(&mut snapped, &mut mirror, &mut snap);
        // Five ticks of water in different places, each filled, only the last taken in.
        let v = c.voxel_volume();
        for t in 0..5i64 {
            world.apply(Command::AddWater { x: 2 + 5 * t, y: 12, z: t as u32 % c.depth, volume_m3: v * 0.5 });
            world.step_with(1);
            copier.fill(&world.view(), plants.view(), beast.view(), &mut snap);
        }
        take(&mut snapped, &mut mirror, &mut snap);
        live.pack(&world.view(), plants.view(), beast.view(), Hint::default());
        same_texels(&live.packer, &snapped.packer, "five fills, one taken", false);
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Delta {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "master"), &self.master);
        r.vec(&child(path, "keyed"), &self.keyed);
        r.vec(&child(path, "wet_bits"), &self.wet_bits);
        r.vec(&child(path, "wet_cells"), &self.wet_cells);
        r.vec(&child(path, "pore_segs"), &self.pore_segs);
        r.vec(&child(path, "pore_at"), &self.pore_at);
        r.vec(&child(path, "pore_scratch"), &self.pore_scratch);
        r.vec(&child(path, "pore_next"), &self.pore_next);
        r.vec(&child(path, "pore_next_at"), &self.pore_next_at);
        r.vec(&child(path, "pore_cols"), &self.pore_cols);
        r.vec(&child(path, "animals"), &self.animals);
        r.vec(&child(path, "dirty"), &self.dirty);
        r.vec(&child(path, "dirty_bits"), &self.dirty_bits);
        r.vec(&child(path, "canopy_cols"), &self.canopy_cols);
        r.vec(&child(path, "changed"), &self.changed);
        r.vec(&child(path, "overflowed"), &self.overflowed);
        r.vec(&child(path, "terrain_cells"), &self.terrain_cells);
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Packer {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "figure_specs"), &self.figure_specs);
        r.vec(&child(path, "figure_emitters"), &self.figure_emitters);
        r.vec(&child(path, "specimens"), &self.specimens);
        r.vec(&child(path, "plant_keys"), &self.plant_keys);
        r.vec(&child(path, "animal_keys"), &self.animal_keys);
        r.vec(&child(path, "roof"), &self.roof);
        r.vec(&child(path, "roof_materials"), &self.roof_materials);
        r.vec(&child(path, "glyphs"), &self.glyphs);
        r.vec(&child(path, "overlay"), &self.overlay);
        r.vec(&child(path, "vines"), &self.vines);
        r.vec(&child(path, "vines_raw"), &self.vines_raw);
        r.vec(&child(path, "candle_class"), &self.candle_class);
        r.vec(&child(path, "ease_dirty"), &self.ease_dirty);
        r.vec(&child(path, "ease_vine_holds"), &self.ease_vine_holds);
        r.vec(&child(path, "ease_targets"), &self.ease_targets);
        r.vec(&child(path, "switched"), &self.switched);
        r.vec(&child(path, "vine_restarted"), &self.vine_restarted);
        crate::memory::map(
            r,
            &child(path, "figure_cells.payload_lower_bound"),
            &self.figure_cells,
        );
        crate::memory::map(
            r,
            &child(path, "vine_at.payload_lower_bound"),
            &self.vine_at,
        );
        crate::memory::map(
            r,
            &child(path, "ease_holds.payload_lower_bound"),
            &self.ease_holds,
        );
        crate::memory::map(
            r,
            &child(path, "ease_fill.payload_lower_bound"),
            &self.ease_fill,
        );
        self.figure_models
            .heap_bytes(r, &child(path, "figure_models"));
        self.stands.heap_bytes(r, &child(path, "stands"));
        self.animals.heap_bytes(r, &child(path, "animals"));
        self.palette.heap_bytes(r, &child(path, "palette"));
        self.roof_snapshot
            .heap_bytes(r, &child(path, "roof_snapshot"));
        self.light.heap_bytes(r, &child(path, "light"));
        self.plants.heap_bytes(r, &child(path, "plants"));
        self.ease.heap_bytes(r, &child(path, "ease"));
        self.style_fades.heap_bytes(r, &child(path, "style_fades"));
        self.vine_fades.heap_bytes(r, &child(path, "vine_fades"));
        self.delta.heap_bytes(r, &child(path, "delta"));
        for value in self.figure_cells.values() {
            if r.shared(std::sync::Arc::as_ptr(value)) {
                r.vec(&child(path, "figure_cells.values"), value);
            }
        }
        for spec in &self.figure_specs {
            spec.heap_bytes(r, &child(path, "figure_specs.items"));
        }
        if let Some((_, _, columns)) = &self.tops_patch {
            r.vec(&child(path, "tops_patch"), columns);
        }
        if let CoreTerrain::Boxes(bricks) = &self.core_terrain {
            r.vec(&child(path, "core_terrain"), bricks);
        }
        r.vec(&child(path, "plane_notes"), &self.plane_notes);
        for (_, _, _, boxes) in &self.plane_notes {
            r.vec(&child(path, "plane_notes.boxes"), boxes);
        }
        if let Some(v) = &self.cover_override {
            r.vec(&child(path, "cover_override"), v);
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for LightPlanes {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "sky"), &self.sky);
        r.vec(&child(path, "canopy_plane"), &self.canopy_plane);
        r.vec(&child(path, "emitters"), &self.emitters);
        r.vec(&child(path, "stand_emitters"), &self.stand_emitters);
        r.vec(&child(path, "animal_emitters"), &self.animal_emitters);
        r.vec(&child(path, "vine_emitters"), &self.vine_emitters);
        crate::memory::set(
            r,
            &child(path, "stand_emitter_cells.payload_lower_bound"),
            &self.stand_emitter_cells,
        );
        self.canopy.heap_bytes(r, &child(path, "canopy"));
        self.glow.heap_bytes(r, &child(path, "glow"));
        self.glow_set.heap_bytes(r, &child(path, "glow_set"));
        self.worker.heap_bytes(r, &child(path, "worker"));
    }
}

impl cubarium_voxel::memory::HeapBytes for Behind {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.copier.heap_bytes(r, &child(path, "copier"));
        self.snap.heap_bytes(r, &child(path, "snap"));
    }
}

impl<T: SinkTarget> cubarium_voxel::memory::HeapBytes for VoxelGpuSink<T> {
    /// Retained presenter and renderer CPU containers, deduplicating shared snapshots.
    /// GPU driver state, worker-thread stacks and in-flight channel payloads remain
    /// in the process RSS remainder. Mapped device upload storage is reported separately.
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.packer.heap_bytes(r, &child(path, "packer"));
        self.mirror.heap_bytes(r, &child(path, "mirror"));
        self.behind.heap_bytes(r, &child(path, "behind"));
        self.tufts.heap_bytes(r, &child(path, "tufts"));
        self.figure_track
            .heap_bytes(r, &child(path, "figure_track"));
        self.figure_pick.heap_bytes(r, &child(path, "figure_pick"));
        r.vec(&child(path, "tops"), &self.tops.1);
        r.vec(&child(path, "emit_cells"), &self.emit_cells);
        r.vec(&child(path, "last_phases"), &self.last_phases);
        self.renderer
            .cpu_heap_bytes(&child(path, "renderer"), &mut |p, a, u| r.record(p, a, u));
        if let Some((core, _)) = &self.core {
            core.cpu_heap_bytes(&child(path, "core"), &mut |p, a, u| r.record(p, a, u));
        }
        if let Some(driver) = &self.sunvis {
            driver.heap_bytes(r, &child(path, "sunvis"));
        }
    }
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// Explicit size of driver-owned mapped uploads; never added to Rust heap totals.
    pub fn mapped_upload_bytes(&self) -> u64 {
        self.renderer.mapped_upload_bytes()
    }

    /// Base device resources including mapped uploads; excludes geometry, bloom
    /// and opaque driver allocations. This is explicitly a lower bound, not VRAM.
    pub fn device_storage_lower_bound(&self) -> u64 {
        self.renderer.device_storage_lower_bound()
    }
}

/// MODELS-WORLD: the sink's building models (see [`VoxelGpuSink::set_standing`]).
struct Buildings {
    config: crate::voxel::buildings::BuildingsConfig,
    lib: Option<Arc<crate::voxel::buildings::Library>>,
    loading: Option<std::sync::mpsc::Receiver<Result<crate::voxel::buildings::Library>>>,
    unavailable: Option<String>,
    standing: Vec<crate::voxel::buildings::Standing>,
    hidden: Vec<[u32; 3]>,
    /// The candidates already said to be missing (each said once, loudly).
    said: std::collections::HashSet<String>,
    revision: u64,
    /// The animals' models before the buildings' in the fine scene.
    offset: usize,
}

impl Buildings {
    fn new(config: crate::voxel::buildings::BuildingsConfig) -> Buildings {
        Buildings { config, lib: None, loading: None, unavailable: None, standing: Vec::new(), hidden: Vec::new(), said: Default::default(), revision: 0, offset: 0 }
    }

    /// Load again from the start (another folder).
    fn reset(&mut self) {
        self.lib = None;
        self.loading = None;
        self.unavailable = None;
        self.said.clear();
    }

    /// Start loading the candidates on a thread of their own, once.
    fn start(&mut self, voxel_m: f64) {
        if self.lib.is_some() || self.loading.is_some() || self.unavailable.is_some() {
            return;
        }
        let dir = self.config.models_dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("building models".into()).spawn(move || {
            let t = Instant::now();
            let lib = crate::voxel::buildings::load(&dir, voxel_m);
            if let Ok(l) = &lib {
                eprintln!("cubarium: {} building models from {} in {:.2} s", l.models.len(), dir.display(), t.elapsed().as_secs_f64());
            }
            let _ = tx.send(lib);
        });
        match spawned {
            Ok(_) => self.loading = Some(rx),
            Err(e) => self.unavailable = Some(format!("no thread to load the building models on: {e}")),
        }
    }

    /// Take the candidates once they are in.
    fn poll(&mut self) {
        let Some(rx) = &self.loading else { return };
        match rx.try_recv() {
            Ok(Ok(lib)) => {
                for (name, why) in &lib.failed {
                    eprintln!("cubarium: building model {name} did not load (its buildings keep today's picture): {why}");
                }
                self.lib = Some(Arc::new(lib));
                self.loading = None;
                self.revision += 1;
            }
            Ok(Err(e)) => {
                eprintln!("cubarium: the building models are unavailable (the buildings keep today's picture): {e:#}");
                self.unavailable = Some(format!("{e:#}"));
                self.loading = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.unavailable = Some("the building models' loader stopped".into());
                self.loading = None;
            }
        }
    }

    /// Say once, loudly, each configured candidate that cannot draw.
    fn missing(&mut self, lib: &crate::voxel::buildings::Library) {
        for subject in crate::voxel::buildings::Subject::ALL {
            let name = self.config.candidate(subject);
            if lib.index(subject, name).is_none() && self.said.insert(format!("{}={name}", subject.name())) {
                eprintln!(
                    "cubarium: no building model {name:?} for the {} (candidates: {}); its buildings keep today's picture",
                    subject.name(),
                    lib.names(subject).join(", ")
                );
            }
        }
    }
}

#[cfg(test)]
mod fine_rig_tests {
    use super::{FineAnimal, FineRigged, pose_fine_animals};
    use cubarium_gpu::fine_pose::{Act, PoseClips, PoseDriver, PoseLook};
    use cubarium_voxel_fauna::Founder;

    /// SHREDDER-APP: each species' bodies reach their own rig. Two synthetic rigs (the second
    /// names its eating clip `cropping` and sits half a voxel back), a body of each eating and
    /// one of a species with no fine model: each rigged body gets its own species' model index,
    /// is posed by its own species' driver alone (eating plays that rig's own eating clip), its
    /// rows shifted by its own offset; the body without a model is not drawn fine.
    #[test]
    fn each_species_bodies_reach_their_own_rig() {
        let a = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        let mut b = a.clone();
        for c in &mut b.clips {
            if c.name == "graze" {
                c.name = "cropping".into();
            }
        }
        let offset_b = [-0.5, 0.0, 0.0];
        let wrap = [None, None];
        let mut rigged = vec![
            FineRigged { founder: Founder::Browser, offset: [0.0; 3], driver: PoseDriver::with_clips(&a, 0.125, wrap, &PoseClips::default()), tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: None, body: None },
            FineRigged {
                founder: Founder::Blind,
                offset: offset_b,
                driver: PoseDriver::with_clips(&b, 0.125, wrap, &PoseClips { eat: "cropping".into(), ..PoseClips::default() }),
                tints: None,
                stages: Vec::new(),
                upright_intents: Vec::new(),
                perched: None, body: None,
            },
        ];
        let species = [(Founder::Browser, 0usize), (Founder::Blind, 2)];
        let animals = [
            FineAnimal::plain(1, Founder::Browser, true),
            FineAnimal::plain(2, Founder::Blind, true),
            FineAnimal::plain(3, Founder::Lanternjaw, true),
        ];
        let seen = [(1, Founder::Browser, [10.0, 10.0]), (2, Founder::Blind, [20.0, 10.0]), (3, Founder::Lanternjaw, [30.0, 10.0])];
        let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.5, speed_smooth_s: 0.05 };
        let mut list = Vec::new();
        let mut rows = Vec::new();
        for f in 0..30 {
            rows.clear();
            list = pose_fine_animals(&mut rigged, &species, &animals, &seen, f as f64 / 60.0, &look, &mut rows);
        }
        let get = |id: u64| list.iter().find(|x| x.0 == id).copied();
        let (_, model_a, pose_a) = get(1).expect("the frondgrazer is drawn fine");
        let (_, model_b, pose_b) = get(2).expect("the littershredder is drawn fine");
        assert!(get(3).is_none(), "a species without a fine model is not drawn fine: {list:?}");
        assert_eq!((model_a, model_b), (0, 2));
        assert_eq!(rigged[0].driver.act(1).map(|x| x.0), Some(Act::Graze));
        assert_eq!(rigged[1].driver.act(2).map(|x| x.0), Some(Act::Graze), "eating plays the littershredder rig's own `cropping`");
        assert!(rigged[0].driver.act(2).is_none() && rigged[1].driver.act(1).is_none(), "a driver saw another species' body");
        let (first_b, n_b) = pose_b.expect("the littershredder is posed");
        let (first_a, n_a) = pose_a.expect("the frondgrazer is posed");
        assert_eq!((n_a, n_b), (a.bones.len() as u32, b.bones.len() as u32));
        let mut want_b = rigged[1].driver.rows(2, &look).unwrap();
        crate::voxel::fine::shift_rows(&mut want_b, offset_b);
        assert_eq!(&rows[first_b as usize..(first_b + n_b) as usize], &want_b[..], "its rows are its own driver's, shifted by its own offset");
        assert_eq!(&rows[first_a as usize..(first_a + n_a) as usize], &rigged[0].driver.rows(1, &look).unwrap()[..]);
    }

    /// BELLWING-LOOK: a body's nectar pigment reaches the colour it is drawn in. A synthetic
    /// rig (red front half, blue back half) with a one-step `tints.json` that turns the red to
    /// amber, magenta or both: a bellwing without pigment draws the red, each pigment its own
    /// colour, both the mix; the blue (untinted) is the same in every row; a capture override
    /// draws every bellwing in the override's row; a body of a species without tints draws
    /// its model's own colours.
    #[test]
    fn a_bodys_pigment_reaches_its_drawn_colour_and_untinted_colours_never_change() {
        use crate::voxel::FineRig;
        let dir = std::env::temp_dir().join(format!("bellwing-tints-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let (red, blue) = ([220u8, 40, 40], [40u8, 60, 220]);
        let hex = |c: [u8; 3]| format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
        let (amber, magenta, mix) = ([255u8, 179, 65], [255u8, 25, 206], [255u8, 128, 153]);
        // Rows (magenta, amber): (0, 0), (0, 1), (1, 0), (1, 1).
        let rows = [red, amber, magenta, mix];
        let doc = format!(
            r#"{{"format":"TINT1","pigments":["magenta","amber"],"steps":1,"colours":{{"{}":[{}]}}}}"#,
            hex(red),
            rows.iter().map(|c| format!("\"{}\"", hex(*c))).collect::<Vec<_>>().join(",")
        );
        std::fs::write(dir.join(cubarium_gpu::fine_tint::FILE), doc).unwrap();
        let entry = FineRig { dir: dir.clone(), per_world: 4, levels: 2, walk_clip: "walk".into(), eat_clip: "graze".into(), ..FineRig::default() };
        let l = crate::voxel::fine::load_rig("bellwing", &entry, 0.125).expect("the rig loads with its tints");
        std::fs::remove_dir_all(&dir).unwrap();
        let tints = l.tints.expect("its tints are read");
        let lin = |c: [u8; 3]| cubarium_gpu::palette::srgb_linear(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
        let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 0.02);
        let stride = tints.stride as usize;
        let red_at = (0..stride).find(|&i| near(l.model.palette[i].base, lin(red))).expect("the red in row 0");
        let blue_at = (0..stride).find(|&i| near(l.model.palette[i].base, lin(blue))).expect("the blue in row 0");
        let wrap = [None, None];
        let rigged = vec![
            FineRigged { founder: Founder::Bellwing, offset: [0.0; 3], driver: PoseDriver::with_clips(&l.rig, 0.125, wrap, &l.clips), tints: Some(tints), stages: Vec::new(), upright_intents: Vec::new(), perched: None, body: None },
            FineRigged { founder: Founder::Browser, offset: [0.0; 3], driver: PoseDriver::with_clips(&rig, 0.125, wrap, &PoseClips::default()), tints: None, stages: Vec::new(), upright_intents: Vec::new(), perched: None, body: None },
        ];
        let body = |id: u64, founder: Founder, pigment: [u8; 2]| FineAnimal { pigment, ..FineAnimal::plain(id, founder, false) };
        let animals = [
            body(1, Founder::Bellwing, [0, 0]),
            body(2, Founder::Bellwing, [0, 255]),
            body(3, Founder::Bellwing, [255, 0]),
            body(4, Founder::Bellwing, [255, 255]),
            body(5, Founder::Browser, [255, 255]),
        ];
        let drawn = |offsets: &rustc_hash::FxHashMap<u64, u32>, id: u64, at: usize| l.model.palette[offsets[&id] as usize + at].base;
        let own = super::fine_tints(&rigged, &animals, None);
        for (id, want) in [(1, red), (2, amber), (3, magenta), (4, mix)] {
            assert_eq!(drawn(&own, id, red_at), lin(want), "body {id}: its pigment's colour");
            assert!(near(drawn(&own, id, blue_at), lin(blue)), "body {id}: the untinted colour stays");
        }
        assert!(!own.contains_key(&5), "a species without tints draws its own colours");
        let forced = super::fine_tints(&rigged, &animals, Some([1.0, 0.0]));
        for id in 1..=4 {
            assert_eq!(drawn(&forced, id, red_at), lin(magenta), "body {id}: the override's row");
        }
    }

    /// BODY-DRAW: a lineage with two bodies. Each colonist is posed by the rig of the body the
    /// stand-in gives it and drawn with that body's model, in the row of its stand-in tone (of
    /// three: row `tone * 3`, a row being the stride); with the second body's rig missing, its
    /// colonists are not drawn fine (they keep their figure), and the first body's still are.
    #[test]
    fn each_colonist_draws_its_stand_in_body_and_tone() {
        use cubarium_gpu::fine_tint::Tints;
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        let wrap = [None, None];
        let tints = Tints { stride: 5, steps: 2 };
        let body = |index: u32, model: usize| FineRigged {
            founder: Founder::Colonist, offset: [0.0; 3], driver: PoseDriver::with_clips(&rig, 0.125, wrap, &PoseClips::default()),
            tints: Some(tints), stages: Vec::new(), upright_intents: Vec::new(), perched: None,
            body: Some(super::FineBody { index, count: 2, model }),
        };
        let mut rigged = vec![body(0, 3), body(1, 7)];
        // The scene's species list names the lineage once a body (each body's model).
        let species = [(Founder::Colonist, 3), (Founder::Colonist, 7)];
        let animals: Vec<FineAnimal> = (1..=40).map(|id| FineAnimal::plain(id, Founder::Colonist, false)).collect();
        let seen: Vec<_> = animals.iter().map(|a| (a.id, a.founder, [a.id as f32, 0.0])).collect();
        let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.5, speed_smooth_s: 0.05 };
        let mut rows = Vec::new();
        let list = pose_fine_animals(&mut rigged, &species, &animals, &seen, 0.0, &look, &mut rows);
        assert_eq!(list.len(), 40, "every colonist is drawn fine");
        let picks: Vec<(u32, u32)> = (1..=40).map(|id| crate::voxel::fine::stand_in(id, 2, 3)).collect();
        assert!(picks.iter().any(|p| p.0 == 0) && picks.iter().any(|p| p.0 == 1), "fixture: both builds among 40 ids");
        for &(id, model, pose) in &list {
            let build = picks[id as usize - 1].0;
            assert_eq!(model, [3, 7][build as usize], "colonist {id}: its body's model");
            assert!(pose.is_some(), "colonist {id}: posed");
            assert!(rigged[build as usize].driver.rows(id, &look).is_some(), "colonist {id}: by its own body's rig");
            assert!(rigged[1 - build as usize].driver.rows(id, &look).is_none(), "colonist {id}: not by the other body's");
        }
        let tone_rows = super::fine_tints(&rigged, &animals, None);
        for id in 1..=40u64 {
            let tone = picks[id as usize - 1].1;
            assert_eq!(tone_rows[&id], tone * 3 * 5, "colonist {id}: its tone's row");
        }
        // The second body's rig did not load.
        let mut first_only = vec![body(0, 3)];
        let list = pose_fine_animals(&mut first_only, &species[..1], &animals, &seen, 0.0, &look, &mut Vec::new());
        let drawn: Vec<u64> = list.iter().map(|l| l.0).collect();
        let want: Vec<u64> = (1..=40).filter(|&id| picks[id as usize - 1].0 == 0).collect();
        assert_eq!(drawn, want, "only the first body's colonists are drawn fine");
    }
}

/// HORIZON: the render core's horizon from the `[light]` knobs, on a world of `voxel_m` metre
/// voxels (VIEW-DISTANCE: the distances are metres, the same on any map).
pub fn horizon_of(light: &crate::voxel::LightConfig, voxel_m: f64) -> cubarium_gpu::wgpu_backend::render_core::horizon::Horizon {
    use cubarium_gpu::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
    use cubarium_voxel::registry::Horizon as H;
    let end = match light.horizon {
        H::Today => LandEnd::Today,
        H::Haze => LandEnd::Haze,
        H::Curve => LandEnd::Curve,
        H::CurveDeep => LandEnd::CurveDeep,
        H::CurveHaze => LandEnd::CurveHaze,
    };
    Horizon::from_metres(end, [light.horizon_distance_m, light.horizon_band_m, light.horizon_limb_m,
        light.horizon_curve_m, light.horizon_deep_curve_m, light.horizon_flat_m], voxel_m)
}

/// CLOUDS: the render core's clouds from the `[render]` knobs.
pub fn clouds_of(render: &crate::voxel::RenderConfig) -> cubarium_gpu::wgpu_backend::render_core::clouds::Clouds {
    use cubarium_gpu::wgpu_backend::render_core::clouds::{CloudLook, CloudView, Clouds, ShadowFrom};
    use cubarium_voxel::registry::{CloudShadowFrom as S, CloudView as V, Clouds as C};
    Clouds {
        look: match render.clouds {
            C::Sky => CloudLook::Sky,
            C::Blocky => CloudLook::Blocky,
            C::Decks => CloudLook::Decks,
        },
        base: render.clouds_base,
        thickness: render.clouds_thickness,
        size: render.clouds_size,
        cell: render.clouds_cell,
        opacity: render.clouds_opacity,
        glow: render.clouds_glow,
        glow_reach: render.clouds_glow_reach,
        shadow: render.clouds_shadow,
        shadow_from: match render.clouds_shadow_from {
            S::Smooth => ShadowFrom::Smooth,
            S::Cells => ShadowFrom::Cells,
        },
        view: match render.clouds_view {
            V::Under => CloudView::Under,
            V::Solid => CloudView::Solid,
            V::ClearView => CloudView::ClearView,
            V::Off => CloudView::Off,
        },
        clear_share: render.clouds_clear_share,
        far: render.clouds_far,
    }
}
