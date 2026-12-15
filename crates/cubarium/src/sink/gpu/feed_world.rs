//! **RENDER-FEED: the presenter's GPU world** (RF-SWITCH checkpoint 2; the plan's §4.5, §4.6,
//! `design/render-feed-plan-2026-11-01.md`).
//!
//! A hosted live world's volume is composed on the GPU from the encoder's lists. Adoption
//! stages each version's lists here ([`FeedWorld::stage`]); nothing reaches the GPU until the
//! frame that shows that version (the **flip**: the frame whose upload carries the renderer's
//! waiting pack, so its meshes, classes and texels are of one version). That frame's
//! [`FeedWorld::frame`] records, into one encoder submitted at once:
//! 1. the versions carried, in order: the scatter of their lane and mark records into
//!    [`WorldFeed`] (`record_apply`; a whole lane or mark list first flushes what precedes it),
//!    their instances, shapes and colour rows into [`LifeFeed`];
//! 2. expand the plant revision and publish its canopy, shading bytes and sparse light pages;
//! 3. the rolling scrub, then the compose of at most `COMPOSE_BUDGET` dirty bricks (terrain,
//!    water and mark bricks first);
//! 4. the brick hierarchy of the bricks composed (`record_hierarchy`, over the core's
//!    `bricks()`), the roof of the columns material records touched (`record_roof`);
//! 5. the columns: water to the core's water surfaces, the material records' boxes to the
//!    slicer's sky-cut, the sky boxes to the resident sky's re-bakes;
//! 6. one bounded frame of the resident sky bake ([`SKY_FRAME_STEPS`]).
//!
//! Every other frame records 2–6 (expiry, the scrub, the compose's leftover, the sky bake),
//! never a new version. Withheld frames are still submitted: nothing staged is lost and
//! nothing rebuilds whole. `record_apply` and `bake_step` advance when recorded, so the
//! encoder is always submitted.
//!
//! **The load** (§4.6): an install's whole lists go up in slices of [`LOAD_SLICE`] bytes a
//! frame (the three byte lanes), the live sky plane is cleared to open sky (255), then every
//! brick is composed over about four frames; then the hierarchy and roof go whole and the
//! sky bakes whole in the background. Frames are withheld until the compose is done.
//!
//! Canopy, plant bytes, glow, the emitter table and the plant pass are checkpoint 3's: plant
//! cells compose without their `b`, and today's plant pass and planes still draw.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::{Context, Result};
use cubarium_gpu::Gpu;
use cubarium_gpu::voxel::{MAX_STYLES, VoxelStyle};
use cubarium_gpu::wgpu_backend::life_feed::{
    GlowParams, GpuInstance, LifeDraw, PlantOccupancy, KeyLayout as GpuKeys, LifeFeed, PLANT_ROLE_BASE, PLANT_ROLES, RevisionWork, ShapeCell as GpuCell,
    ShapeLib as GpuShapes,
};
use cubarium_gpu::wgpu_backend::finish_aside::{Finishing, PictureFinish};
use cubarium_gpu::wgpu_backend::memory::FaultScope;
use cubarium_gpu::wgpu_backend::render_core::{RenderCore, TerrainChange};
use cubarium_gpu::wgpu_backend::sky_bake::SkyBakeTables;
use cubarium_gpu::wgpu_backend::upload::{Upload, UploadRing};
use cubarium_gpu::wgpu_backend::voxel::VoxelRenderer;
use cubarium_gpu::wgpu_backend::world_feed::{
    COMPOSE_BUDGET, Columns, FeedMaterial, LIST_CAP, Lane, LaneList, LaneLists, MarkList, SCRUB, SKY_FRAME_STEPS, SkyResident, WholeSlice,
    WorldFeed, roof_storage_ok,
};
use cubarium_gpu::wgpu_backend::life_feed::LifeWind;
use cubarium_voxel::registry::LifeStep;
use rustc_hash::FxHashMap;

use super::CoreTerrain;
use super::encode::Encoded;
use super::palette::{curve_of, voxel_style};

/// Bytes of whole lanes a load frame uploads (§4.6: 32 MiB slices).
pub(super) const LOAD_SLICE: usize = 32 << 20;
/// RF-SWITCH 4c (tests): a smaller load slice than [`LOAD_SLICE`] (0: that), so a small
/// world's load spans frames. One process per test (nextest): a global is the test's own.
#[cfg(test)]
pub(super) static TEST_LOAD_SLICE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The bytes one load frame carries ([`LOAD_SLICE`], or a test's).
fn load_slice() -> usize {
    #[cfg(test)]
    {
        let s = TEST_LOAD_SLICE.load(std::sync::atomic::Ordering::Relaxed);
        if s > 0 {
            return s;
        }
    }
    LOAD_SLICE
}
/// The feed's own upload ring: slots and their size (a version's lists; more spills).
const RING_SLOTS: usize = 6;
const RING_SLOT: u64 = 4 << 20;

/// One adopted version's lists, as staged and not yet applied.
struct Version {
    /// The renderer's upload has carried this version's pack: the next frame applies it.
    carried: bool,
    lanes: LaneLists,
    /// Whole byte lanes (a list past `LIST_CAP`), each with its lane.
    whole: Vec<(Lane, Vec<u8>)>,
    marks: MarkList,
    marks_whole: bool,
    upserts: Vec<GpuInstance>,
    removes: Vec<u32>,
    instances_whole: bool,
    rows: Vec<(u32, VoxelStyle)>,
    boxes: CoreTerrain,
    epoch: f64,
    /// The world tick it is of (PIC-SHAPES: what a picture shows, metered).
    tick: u64,
    /// The glow the instances do not carry, as of this version.
    glow: Option<std::sync::Arc<super::encode::MarkGlow>>,
}

/// An install's whole lanes going up.
struct Load {
    lanes: Vec<(Lane, Vec<u8>)>,
    /// The lane being sent, and its next byte.
    lane: usize,
    at: usize,
    /// The next z slab of the live sky plane to clear.
    sky_z: u32,
    /// Compose frames left once the lanes are up.
    compose: u32,
    /// Every brick is to be marked dirty first (a new renderer over the same lanes).
    dirty_all: bool,
}

/// What one [`FeedWorld::frame`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FeedFrame {
    /// Versions applied (scattered) this frame.
    pub applied: usize,
    /// The load finished this frame.
    pub loaded: bool,
    /// A whole sky bake landed this frame.
    pub sky_swapped: bool,
}

/// Holding the immutable inputs keeps their addresses unique. With the same frame
/// clock, the mark ramps, vine fades and animal emitters give the same source lists.
struct GlowFrom {
    marks: Option<Arc<super::encode::MarkGlow>>,
    animals: Arc<[([u32; 3], [f32; 3])]>,
    clock: u64,
    /// The published plant revision and candle gains in the renderer's glow texture.
    /// An unlit frame may have updated the lists without writing that texture.
    volume: Option<(u64, Vec<f32>)>,
    /// FEED-PACE: the glow's host sources and the emitter table's host entries they gave
    /// at `clock` (a moved clock that gives the same lists sets nothing again).
    sources: Vec<([u32; 3], [f32; 3])>,
    cells: Vec<cubarium_gpu::voxel::EmitCell>,
}

impl GlowFrom {
    #[cfg(test)]
    fn same_sources(&self, marks: &Arc<super::encode::MarkGlow>, animals: &Arc<[([u32; 3], [f32; 3])]>, now: f64) -> bool {
        self.clock == now.to_bits() && self.same_lists(Some(marks), animals)
    }

    /// The same mark list (or none) and animal emitters, at whatever clock.
    fn same_lists(&self, marks: Option<&Arc<super::encode::MarkGlow>>, animals: &Arc<[([u32; 3], [f32; 3])]>) -> bool {
        let marks = match (&self.marks, marks) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        marks && Arc::ptr_eq(&self.animals, animals)
    }

    /// Once the sources match, a new world version can still change terrain or
    /// the clock epoch. A delayed plant publication or changed claim can arrive
    /// without a new version, even when the clock stands still.
    fn same_volume(&self, applied: usize, pages: usize, revision: u64, gains: &[f32]) -> bool {
        applied == 0 && pages == 0 && self.volume.as_ref().is_some_and(|(plants, old)| {
            *plants == revision && old == gains
        })
    }
}

/// **The presenter's GPU world.** See the module header.
pub(super) struct FeedWorld {
    world: WorldFeed,
    life: LifeFeed,
    occupancy: PlantOccupancy,
    // Fine replacements captured with the carried plant records. While a dense
    // revision is building, later packets go to the following revision.
    pub(super) fine_plants: Option<std::sync::Arc<Vec<super::PlantSlot>>>,
    fine_building: Option<std::sync::Arc<Vec<super::PlantSlot>>>,
    pub(super) fine_next: Option<std::sync::Arc<Vec<super::PlantSlot>>>,
    terrain_pending: bool,
    sky: Option<SkyResident>,
    /// The shape library as the GPU has it (it only grows).
    shapes: GpuShapes,
    shapes_sent: usize,
    /// Taken while a frame records.
    ring: Option<UploadRing>,
    pending: VecDeque<Version>,
    load: Option<Load>,
    /// Slots holding a record (a whole instance list clears them), and each one's stand: the
    /// slot table picks name stands by (RF-SWITCH 3), as of the versions applied.
    live: FxHashMap<u32, u64>,
    /// RF-SWITCH 3: the mark emitters and vine fades of the versions applied, evaluated on
    /// the frame clock each frame into the glow's sources and the emitter table.
    mark_glow: Option<std::sync::Arc<super::encode::MarkGlow>>,
    pub(super) animal_emitters: std::sync::Arc<[([u32; 3], [f32; 3])]>,
    glow_from: Option<GlowFrom>,
    /// The epoch of the records applied: the life clock is the frame clock less it.
    epoch: f64,
    /// The mark style table (the encoder's palette), its candle curves, and its key.
    styles: Vec<VoxelStyle>,
    curves: [u8; MAX_STYLES],
    styles_key: u64,
    /// Per texture role, the sum of its colour rows' wood, crown and heart and their count:
    /// the plain colour of its role slot (`life_feed::PLANT_ROLE_BASE`).
    roles: [([f64; 12], u32); PLANT_ROLES as usize],
    /// The sky-cut boxes of the versions applied since the core last took them.
    terrain: CoreTerrain,
    /// Frames the compose may still be working off what the last applied versions dirtied.
    compose_tail: u32,
    /// One bit a `Material` code: solid (the glow's air, `LifeFeed::record_glow_terrain`).
    solid: [u32; 8],
    /// The terrain lane moved since the glow's air was counted.
    terrain_moved: bool,
    /// What the plant pass drew last (a render core made later starts from it).
    draw: Option<LifeDraw>,
    /// Versions staged and applied, ever (tests).
    pub(super) staged: u64,
    pub(super) applied: u64,
    /// PIC-SHAPES: the world tick of the newest version applied: what the frames since show.
    pub(super) shown_tick: u64,
    /// PIC-SHAPES (CUBARIUM_FRAME_LOG): this frame's milliseconds growing the GPU's shape
    /// library, read by the frame's meter.
    shapes_ms: f64,
    /// RF-SWITCH 4b: each frame's GPU timestamps between its stages, with the scrub's fixed
    /// count and the plant cell total in the read-back's two spare words (where the device
    /// stamps inside encoders). Each submission drains all completed readbacks.
    timing: cubarium_gpu::wgpu_backend::timing::Timing,
    timed: Vec<FeedTimes>,
    /// FRAME-TAILS: the last frame's CPU milliseconds outside the plant revision's steps,
    /// which this frame's revision budget makes room for ([`plant_budget`]).
    other_ms: f64,
    /// PRESENT-PACE: the thread a split revision's steps run on ([`FeedWorld::split_revisions`];
    /// started by the first revision handed to it).
    revisions: Option<RevisionWorker>,
    /// FEED-PACE: frames each stage ([`FEED_PASS_NAMES`]) recorded work in, and frames it
    /// recorded none, ever (the `feed_cpu` meter event's `runs` and `skips`).
    pub(super) stage_runs: [u64; FEED_PASS_NAMES.len()],
    pub(super) stage_skips: [u64; FEED_PASS_NAMES.len()],
    /// FEED-PACE: the frame clock the held emitter table was made at, and the clock, breeze
    /// and candle gains the held plant draw ([`Self::draw`]) was made with: a frame whose
    /// inputs are those, over a life that did not move, makes neither again.
    emit_at: Option<u64>,
    drawn: Option<(u64, cubarium_gpu::wgpu_backend::life_feed::LifeWind, Vec<f32>)>,
    /// What the last frame's stages did (tests and the meter).
    last: StageWork,
    /// FEED-STEP: `[light] life_step`: the clock a changing plant record's look follows.
    life_step: LifeStep,
    /// FEED-STEP (`LifeStep::Tick`): the life clock's step, taken at the first picture that
    /// showed the newest world tick.
    stepped: Option<Stepped>,
    /// FEED-STEP: frames this feed submitted commands in, ever, and the last frame recorded
    /// nothing because nothing was owed between two ticks (tests and the meter).
    pub(super) submits: u64,
    pub(super) idle: bool,
    /// FEED-STEP: why the last frame was not idle ([`FeedWorld::tick_busy`]; tests, the meter).
    pub(super) busy: &'static str,
    /// FEED-STEP (tests): the next frame runs its stages, whatever [`FeedWorld::tick_busy`] says.
    #[cfg(test)]
    pub(super) no_idle: bool,
}

/// FEED-STEP: **the life clock's step** under `LifeStep::Tick`: the world tick shown, the
/// picture clock at the first picture that showed it, and the candle gains then (the glow
/// volume's: the light the glowcaps cast follows the tick, as the packer's does, while the
/// caps themselves keep the picture's gains in the plant draw).
#[derive(Clone, Debug, PartialEq)]
struct Stepped {
    tick: u64,
    at: f64,
    gains: Vec<f32>,
}

/// FEED-STEP: the plant draw's key for a breeze: its clock matters only while the breeze
/// blows (`life_draw.rs`'s `WindUniform::of` reads `seconds` only then), so a calm breeze
/// keys as one draw whatever the picture's clock.
fn sway_key(w: LifeWind) -> LifeWind {
    if w.breeze.period_s > 0.0 && w.seconds.is_finite() { w } else { LifeWind { seconds: 0.0, ..w } }
}

/// FEED-PACE: what one frame's stages did, for the `feed_cpu` meter event and the stage
/// counters: whether each stage ([`FEED_PASS_NAMES`]) recorded work, and the work's size.
#[derive(Clone, Copy, Debug, Default)]
struct StageWork {
    ran: [bool; FEED_PASS_NAMES.len()],
    glow_terrain: bool,
    canopy: u32,
    bytes: bool,
    scrub: u32,
    compose: bool,
    pages: usize,
    roof: bool,
    resolve: bool,
    sky_groups: u64,
    sky_words: u64,
    sky_whole: bool,
    glow: bool,
    emit_cap: u32,
    draw: bool,
    /// FEED-STEP (the meter): why each stage ([`FEED_PASS_NAMES`]) that ran ran; empty for one
    /// that did not.
    why: [&'static str; FEED_PASS_NAMES.len()],
}

/// RF-SWITCH 4b: **the GPU world's stages a frame, timed** ([`FeedWorld::take_times`]): the
/// scatter (and load slices), the instance expansion, the canopy, the plant bytes, scrub and
/// compose, the hierarchy and roof, the sky bake, the glow, the emitter table, and the plant
/// pass's draw list. The plant cull runs inside the core's plant pass (its `plants` time).
pub(crate) const FEED_PASS_NAMES: [&str; FEED_STAMPS as usize - 1] =
    ["feed_scatter", "feed_expand", "feed_canopy", "feed_compose", "feed_derive", "feed_sky", "feed_glow", "feed_emit", "feed_draw"];
const FEED_STAMPS: u32 = 10;

/// FINISH-ASIDE: the feed's stamp its recording is cut at when its picture finishes aside:
/// the scatter, expansion, canopy, plant bytes, scrub and compose go to a helper to finish
/// while the hierarchy, roof, sky, glow, emitter table and plant draw list are recorded (about
/// two thirds and one third of the feed's recording, `feed_cpu` laps).
const FEED_CUT: u32 = 4;

/// RF-SWITCH 4b: one timed GPU-world frame: each stage's GPU ms ([`FEED_PASS_NAMES`]), the
/// scrub's running count of stale texels fixed, and the plant cells expanded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FeedTimes {
    pub(crate) ms: [f64; FEED_STAMPS as usize - 1],
    pub(crate) scrub_fixed_texels: u32,
    pub(crate) plant_cells: u32,
    /// GPU-PROF: the GPU clock (ms) at the frame's first and last stamp (the render core's
    /// `CoreTimes::span_ms` is on the same clock).
    pub(crate) span_ms: [f64; 2],
}

/// RF-SWITCH 4b: the largest S (pixels a voxel) the plant pass's visibility key holds under
/// `FEED_LIFE`.
pub(super) const FEED_MAX_S: u32 = 16;

/// FRAME-TAILS: the stands a plant revision batch plans at most (and the front's writes it
/// plans at once).
const PLANT_BATCH: usize = 512;
/// FRAME-TAILS: **a GPU world frame's CPU milliseconds** the plant revision's steps fill up
/// to (`LifeFeed::set_revision_frame_budget`): what the last frame spent outside them is
/// left out, and the steps get between [`PLANT_STEPS_MIN_MS`] and [`PLANT_STEPS_MAX_MS`]. A
/// frame's revision work stays under the larger whatever arrives (plus one step, a batch of
/// [`PLANT_BATCH`] stands at most); a big revision takes more frames, and a frame busy with
/// a flood's canopy plans less. CUBARIUM_PLANT_FRAME_MS overrides the frame's milliseconds
/// (measurement).
const PLANT_FRAME_MS: f64 = 14.0;
const PLANT_STEPS_MIN_MS: f64 = 3.0;
const PLANT_STEPS_MAX_MS: f64 = 10.0;

fn plant_budget(other_ms: f64) -> f64 {
    static FRAME: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let frame = *FRAME.get_or_init(|| std::env::var("CUBARIUM_PLANT_FRAME_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(PLANT_FRAME_MS));
    (frame - other_ms).clamp(PLANT_STEPS_MIN_MS, PLANT_STEPS_MAX_MS)
}

/// The `Material` code table the compose packs terrain by: each code's `VoxelTexel` bytes and
/// whether it holds pore water (`texel_of`'s rule).
fn feed_materials(materials: &cubarium_voxel::material::Materials) -> Vec<FeedMaterial> {
    let mut out = vec![FeedMaterial::default(); 256];
    for m in cubarium_voxel::Material::ALL {
        out[m as usize] = FeedMaterial::of_code(m as u8, materials.pore_capacity(m) > 0.0);
    }
    out
}

impl FeedWorld {
    /// The GPU world of a `dims` world (a torus when `wrap_z`), drawing into `renderer`'s
    /// volume, roof and sky planes, which it takes ([`VoxelRenderer::take_feed_planes`]); the
    /// roof and the sky only where the device writes `R8Uint` storage, else they stay on the
    /// CPU path. `sky_fan` is the world's fan tables (`None`: no resident sky).
    pub(super) fn new(
        gpu: &Gpu,
        renderer: &mut VoxelRenderer,
        world: &cubarium_voxel::Config,
        timing: cubarium_gpu::wgpu_backend::life_feed::LifeTiming,
        glow: GlowParams,
        bend: f32,
        sky_fan: Option<SkyBakeTables<'_>>,
    ) -> Result<FeedWorld> {
        let p = renderer.params();
        let dims = (p.width, p.height, p.depth);
        anyhow::ensure!(dims == (world.width, world.height, world.depth), "the renderer is not the world's shape");
        // RF-SWITCH 4b: the plant pass's visibility key under FEED_LIFE keeps 11 texel bits
        // (`rcore_plant.wgsl` plantVisBits), which hold a texel word at S <= 16 only.
        anyhow::ensure!(p.s <= FEED_MAX_S, "the GPU world's plant pass needs S <= {FEED_MAX_S} (its visibility key keeps 11 texel bits); this view has S = {}", p.s);
        let wrap_z = p.wrap_z;
        let feed = WorldFeed::new(gpu, dims, wrap_z, &feed_materials(&world.materials)).context("the GPU world's lanes")?;
        let k = super::encode::KeyLayout::current();
        let keys = GpuKeys { materials: k.materials, bands: k.bands, wilt_levels: k.wilt_levels, warm: k.warm, lip_material: k.lip_material };
        let shapes = GpuShapes::new(keys);
        let mut life = LifeFeed::new(gpu, dims, wrap_z, &shapes).context("the GPU world's instances")?;
        life.set_revision_budget(PLANT_BATCH);
        life.set_revision_frame_budget(Some(PLANT_STEPS_MAX_MS));
        life.set_timing(timing);
        life.set_bend_exponent(bend);
        life.set_glow(glow);
        let mut solid = [0u32; 8];
        for m in cubarium_voxel::Material::ALL {
            if m.is_solid() {
                solid[m as usize >> 5] |= 1 << (m as usize & 31);
            }
        }
        let storage = roof_storage_ok(gpu);
        let sky = match sky_fan.filter(|_| storage && p.lit) {
            Some(tables) => Some(SkyResident::new(gpu, &feed, &tables).context("the resident sky")?),
            None => None,
        };
        renderer.take_feed_planes(gpu, storage, sky.is_some())?;
        renderer.take_feed_life(gpu)?;
        // No whole volume goes up in slices: the lanes do.
        renderer.set_sliced_whole(false);
        let occupancy = PlantOccupancy::new(gpu, dims);
        renderer.set_plant_light(gpu, occupancy.texture(), occupancy.resolved());
        Ok(FeedWorld {
            world: feed,
            occupancy,
            fine_plants: None,
            fine_building: None,
            fine_next: None,
            terrain_pending: false,
            life,
            sky,
            shapes,
            shapes_sent: 0,
            ring: Some(UploadRing::new(gpu, RING_SLOT, RING_SLOTS)),
            pending: VecDeque::new(),
            load: None,
            live: FxHashMap::default(),
            mark_glow: None,
            glow_from: None,
            animal_emitters: Default::default(),
            epoch: 0.0,
            styles: vec![VoxelStyle::default(); MAX_STYLES],
            curves: [0; MAX_STYLES],
            styles_key: 1 << 63,
            roles: [([0.0; 12], 0); PLANT_ROLES as usize],
            terrain: CoreTerrain::Nothing,
            compose_tail: 0,
            solid,
            terrain_moved: true,
            draw: None,
            staged: 0,
            applied: 0,
            shown_tick: 0,
            shapes_ms: 0.0,
            other_ms: 0.0,
            timing: Default::default(),
            timed: Vec::new(),
            revisions: None,
            stage_runs: [0; FEED_PASS_NAMES.len()],
            stage_skips: [0; FEED_PASS_NAMES.len()],
            emit_at: None,
            drawn: None,
            last: StageWork::default(),
            life_step: LifeStep::Picture,
            stepped: None,
            submits: 0,
            idle: false,
            busy: "",
            #[cfg(test)]
            no_idle: false,
        })
    }

    /// FEED-STEP: **the clock a changing plant record's look follows** (`[light] life_step`):
    /// every picture's (`Picture`, today's), or the picture clock held from the first picture
    /// that shows each new world tick (`Tick`). A change takes the next picture's clock.
    pub(super) fn set_life_step(&mut self, step: LifeStep) {
        if step != self.life_step {
            self.life_step = step;
            self.stepped = None;
        }
    }

    /// FEED-STEP: the life clock's picture-clock second this frame, and whether this frame
    /// shows a new world tick (always, under `Picture`). Under `Tick` the first frame that
    /// shows a new tick takes `now` and the candle gains then; later ones hold them.
    fn life_now(&mut self, now: f64, gains: impl FnOnce() -> Vec<f32>) -> (f64, bool) {
        match self.life_step {
            LifeStep::Picture => (now, true),
            LifeStep::Tick => match &self.stepped {
                Some(s) if s.tick == self.shown_tick => (s.at, false),
                _ => {
                    self.stepped = Some(Stepped { tick: self.shown_tick, at: now, gains: gains() });
                    (now, true)
                }
            },
        }
    }

    /// FEED-STEP: **a picture between two ticks with nothing arriving** (`Tick` only): it
    /// shows the tick the last picture showed (no version carried or waiting, no load), and
    /// every stage would record nothing at the held life clock: no revision to bring back or
    /// step, no expansion batch, no terrain moved or columns to hand on, no canopy, plant
    /// bytes or light page owed, no compose or roof owed, the sky idle, and the glow, the
    /// emitter table and the plant draw held at their inputs (the same mark list and animal
    /// emitters, the held clock and gains, the same breeze). The scrub waits for the next
    /// tick's picture under `Tick`; the last compose's counts are left as it left them (the
    /// next frame that records zeroes them). Such a frame records and submits nothing
    /// ([`Self::idle_frame`]): the device is left as the stages would have left it. `None`:
    /// such a frame; else the first thing owed (the meter's `busy`).
    fn tick_busy(&self, carried: bool, renderer: &VoxelRenderer) -> Option<&'static str> {
        #[cfg(test)]
        if self.no_idle {
            return Some("test");
        }
        if self.life_step != LifeStep::Tick {
            return Some("picture");
        }
        let Some(step) = &self.stepped else { return Some("tick") };
        if step.tick != self.shown_tick || carried || self.withholds() || self.world.staged() > 0 {
            return Some("tick");
        }
        if self.revisions.as_ref().is_some_and(RevisionWorker::has_back) || !self.life.expansion_quiet() {
            return Some("expand");
        }
        let planes = renderer.feed_planes();
        let lit = renderer.params().lit;
        if (planes.life && lit && self.terrain_moved) || self.terrain_pending || !matches!(self.terrain, CoreTerrain::Nothing)
            || self.world.columns_pending()
        {
            return Some("terrain");
        }
        let clock = (step.at - self.epoch) as f32;
        if planes.life && lit && !self.life.canopy_idle(clock) {
            return Some("canopy");
        }
        if !self.life.bytes_idle() || !self.occupancy.quiet(lit) {
            return Some("pages");
        }
        // The last compose's counts (`skip_compose` zeroes them on the next frame that records)
        // stay as that compose left them: only the counters' readers (tests, tools) see them.
        if self.world.compose_owed() || (planes.roof && self.world.roof_owed()) {
            return Some("compose");
        }
        if self.sky.as_ref().is_some_and(|s| !s.idle()) {
            return Some("sky");
        }
        if planes.life {
            let at = step.at.to_bits();
            let Some(g) = &self.glow_from else { return Some("glow") };
            if g.clock != at || !g.same_lists(self.mark_glow.as_ref(), &self.animal_emitters) {
                return Some("hosts");
            }
            if lit && !g.same_volume(0, 0, self.life.published_revision(), &step.gains) {
                return Some("glow");
            }
            if self.emit_at != Some(at) {
                return Some("emit");
            }
            if let Some(wind) = renderer.life_wind()
                && (self.draw.is_none() || self.drawn.as_ref() != Some(&(at, sway_key(wind), renderer.emit_gains())))
            {
                return Some("draw");
            }
        }
        None
    }

    /// FEED-STEP: **a frame with nothing to record** ([`Self::tick_busy`]): what the stages do
    /// on the CPU when they record nothing (the expansion's quiet advance, the fine rows'
    /// hand-over, the compose's countdown, the plant draw handed to the core), no command
    /// and no submission. The revision thread still gets this frame's steps.
    #[allow(clippy::too_many_arguments)]
    fn idle_frame(
        &mut self, gpu: &Arc<Gpu>, renderer: &mut VoxelRenderer, core: Option<&mut RenderCore>,
        began: std::time::Instant, metered: bool, plants_ready: impl FnOnce(&Arc<Vec<super::PlantSlot>>),
    ) -> FeedFrame {
        self.life.advance_quiet();
        if !self.life.staging_revision() && self.fine_next.is_some() {
            self.fine_building = self.fine_next.take();
        }
        if !self.life.staging_revision() && self.fine_building.is_some() {
            self.fine_plants = self.fine_building.take();
        }
        if !self.withholds() && let Some(rows) = &self.fine_plants {
            plants_ready(rows);
        }
        renderer.set_plant_light(gpu, self.occupancy.texture(), self.occupancy.resolved());
        self.compose_tail = self.compose_tail.saturating_sub(1);
        if renderer.feed_planes().life && renderer.life_wind().is_some() {
            self.life.set_previous_tips(core.as_ref().is_some_and(|c| c.object_motion()));
            if let Some(core) = core {
                core.set_life_draw(self.draw.clone());
            }
        }
        for skips in &mut self.stage_skips {
            *skips += 1;
        }
        self.last = StageWork::default();
        self.idle = true;
        self.shapes_ms = 0.0;
        self.other_ms = began.elapsed().as_secs_f64() * 1e3;
        if metered {
            let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            eprintln!("RENDER_METER {}", serde_json::json!({"event":"feed_cpu","wall_s":wall_s,"wait_ms":0.0,"laps":[],
                "recorded_ms":0.0,"ms":began.elapsed().as_secs_f64() * 1e3,"parts":{},"finish_ms":0.0,"shapes_ms":0.0,
                "shapes":self.shapes.len(),"shape_words":self.shapes.words_len(),"glow_at_ms":0.0,"glow_reused":true,
                "applied":0,"tick":self.shown_tick,"changing":self.life.changing(),"staging":self.life.staging_revision(),
                "life_step":self.life_step.name(),"idle":true,"new_tick":false,
                "work":{"ran":StageWork::default().ran.map(u8::from),"why":StageWork::default().why,"glow_terrain":false,"canopy_jobs":0,"bytes":false,
                    "pages":0,"scrub":0,"compose":false,"resolve":false,"roof":false,"sky_groups":0,"sky_words":0,
                    "sky_whole":self.sky.as_ref().is_some_and(SkyResident::baking_whole),"glow":false,"emit_cap":0,"draw":false,
                    "runs":self.stage_runs,"skips":self.stage_skips}}));
        }
        self.hand_revision(gpu);
        FeedFrame::default()
    }

    /// **A new renderer over the same world** (the fixed view's detail projection): it takes
    /// the feed's planes, and the volume, roof and sky are made again from the lanes as a load
    /// makes them (no lanes to send). Versions not applied stay staged.
    pub(super) fn rebind(&mut self, gpu: &Gpu, renderer: &mut VoxelRenderer) -> Result<()> {
        self.glow_from = None;
        self.emit_at = None;
        self.drawn = None;
        renderer.take_feed_planes(gpu, roof_storage_ok(gpu), self.sky.is_some())?;
        renderer.take_feed_life(gpu)?;
        renderer.set_plant_light(gpu, self.occupancy.texture(), self.occupancy.resolved());
        renderer.set_sliced_whole(false);
        self.life.rebuild_planes();
        let d = self.world.dims().2;
        self.load = Some(Load {
            lanes: Vec::new(),
            lane: 0,
            at: 0,
            sky_z: if self.sky.is_some() { 0 } else { d },
            compose: self.world.bricks().div_ceil(COMPOSE_BUDGET) + 1,
            dirty_all: true,
        });
        Ok(())
    }

    /// PRESENT-PACE: **the plant revision's steps run off the presenter from now on**: each
    /// revision forked in a frame goes, once that frame is submitted
    /// ([`FeedWorld::hand_revision`]), to a thread of this world's own, which runs each later
    /// frame's steps (the budget the presenter would have given them) and hands it back
    /// planned; the frame after publishes it, as before.
    pub(super) fn split_revisions(&mut self) {
        self.life.set_revision_split(true);
    }

    /// PRESENT-PACE: after a frame's submit: hand a revision forked in it to the revision
    /// thread (started here, on the presenter, so it runs where the presenter may), and the
    /// frame's steps to one away. A thread that cannot start leaves the revision here.
    pub(super) fn hand_revision(&mut self, gpu: &std::sync::Arc<Gpu>) {
        let clock = self.life.revision_clock();
        if let Some(work) = self.life.take_revision() {
            if self.revisions.is_none() {
                match RevisionWorker::start(gpu.clone(), plant_budget(0.0)) {
                    Ok(w) => self.revisions = Some(w),
                    Err(e) => {
                        eprintln!("cubarium: the plant revision thread did not start; revisions step on the presenter: {e:#}");
                        self.life.set_revision_split(false);
                        self.life.bring_back(work);
                        return;
                    }
                }
            }
            if let Some(w) = &self.revisions {
                w.hand(Some(work), clock);
            }
        } else if self.life.revision_away()
            && let Some(w) = &self.revisions
        {
            w.hand(None, clock);
        }
    }

    /// **A pick's stand** (RF-SWITCH 3): the stand whose instance holds `slot` in the versions
    /// applied (what the frames since show).
    #[cfg(test)]
    pub(super) fn stand_of_slot(&self, slot: u32) -> Option<u64> {
        self.live.get(&slot).copied()
    }

    /// Reverse lookup for slot checks. The fine pass gets the slot on the fed record.
    #[cfg(test)]
    pub(super) fn slot_of_stand(&self, stand: u64) -> Option<u32> {
        self.live.iter().find_map(|(&slot, &id)| (id == stand).then_some(slot))
    }

    /// The row a colour key draws (tests).
    #[cfg(test)]
    pub(super) fn row_of_key(&self, key: u32) -> cubarium_gpu::voxel::VoxelStyle {
        self.life.row_of(key)
    }

    /// FEED-STEP (tests): the next frame runs its stages whatever is held: the canopy and plant
    /// bytes rebuilt whole, the glow, the emitter table and the plant draw recorded again,
    /// none of them skipped as idle.
    #[cfg(test)]
    pub(super) fn redo_held(&mut self) {
        self.no_idle = true;
        self.glow_from = None;
        self.emit_at = None;
        self.drawn = None;
        self.life.rebuild_planes();
    }

    /// The life feed (tests: its glow's sources).
    #[cfg(test)]
    pub(super) fn life(&self) -> &LifeFeed {
        &self.life
    }

    /// What the plant pass drew in the last frame (a render core made since draws it).
    pub(super) fn shadow_feed(&self) -> &LifeFeed { &self.life }

    pub(super) fn life_draw(&self) -> Option<LifeDraw> {
        self.draw.clone()
    }

    /// Whether the sky is the resident bake's (the pack bakes none).
    pub(super) fn sky_resident(&self) -> bool {
        self.sky.is_some()
    }

    /// The GPU world (tests, and [`super::hosted::Hosted::read_volume`]).
    pub(super) fn world(&self) -> &WorldFeed {
        &self.world
    }

    /// The mark style table, its curves and the key it goes up under: what the renderer's
    /// style plane holds while the GPU world composes (the encoder's palette slots).
    pub(super) fn mark_styles(&self) -> (&[VoxelStyle], &[u8; MAX_STYLES], u64) {
        (&self.styles, &self.curves, self.styles_key)
    }

    /// **Frames are withheld**: the load is not done, or a version the renderer carried is not
    /// applied yet.
    pub(super) fn withholds(&self) -> bool {
        self.load.is_some() || self.pending.iter().any(|v| v.carried)
    }

    /// Frames are owed whether or not anything moves: the load, a version to apply, the
    /// compose's leftover, the sky bake.
    pub(super) fn owed(&self) -> bool {
        self.withholds() || self.life.revisions_owed() || self.compose_tail > 0 || self.sky.as_ref().is_some_and(|s| !s.idle())
    }

    /// The mark style table of version `e`, if it carries one: the slots the encoder gave its
    /// styles, which the renderer's style plane must hold for the composed marks.
    pub(super) fn set_styles(&mut self, e: &Encoded) {
        if let Some(styles) = &e.styles {
            for (slot, key) in styles.iter().enumerate().take(MAX_STYLES) {
                (self.styles[slot], self.curves[slot]) = key.as_ref().map_or((VoxelStyle::default(), 0), |k| (voxel_style(k), curve_of(k)));
            }
            self.put_roles();
            self.styles_key += 1;
        }
    }

    /// The plant role slots (`life_feed::PLANT_ROLE_BASE`): each role (the wood alpha, so a
    /// drape cell's `cordCell` holds) in the mean colour of its rows, no face slots, no
    /// emission. Only readers that never see the colour rows draw with them (the mirror).
    fn put_roles(&mut self) {
        for (role, (sum, n)) in self.roles.iter().enumerate() {
            let k = 1.0 / f64::from((*n).max(1));
            let c = |i: usize| [(sum[i] * k) as f32, (sum[i + 1] * k) as f32, (sum[i + 2] * k) as f32];
            let [w, cr, h] = [c(0), c(4), c(8)];
            let slot = PLANT_ROLE_BASE as usize + role;
            self.styles[slot] = VoxelStyle {
                wood: [w[0], w[1], w[2], role as f32],
                crown: [cr[0], cr[1], cr[2], 0.0],
                heart: [h[0], h[1], h[2], 0.0],
                emit: [0.0; 4],
            };
            self.curves[slot] = 0;
        }
    }

    /// Colour rows arriving: their colours into their roles' means.
    fn count_roles(&mut self, rows: &[(u32, VoxelStyle)]) {
        if rows.is_empty() {
            return;
        }
        for (_, r) in rows {
            let role = (r.wood[3].max(0.0).round() as usize).min(PLANT_ROLES as usize - 1);
            let (sum, n) = &mut self.roles[role];
            for (i, col) in [r.wood, r.crown, r.heart].iter().enumerate() {
                for j in 0..3 {
                    sum[4 * i + j] += f64::from(col[j]);
                }
            }
            *n += 1;
        }
        self.put_roles();
        self.styles_key += 1;
    }

    /// **Stage one version's lists** (adoption, or an install's whole lists), applied by the
    /// frame that carries its pack. The mark style table and the shape library move now (the
    /// renderer's store takes the styles with the pack; shapes only add).
    pub(super) fn stage(&mut self, e: Box<Encoded>) -> Result<()> {
        let e = *e;
        self.staged += 1;
        self.set_styles(&e);
        if e.whole {
            self.shapes = GpuShapes::new(self.shapes.keys);
            self.shapes_sent = 0;
            self.roles = [([0.0; 12], 0); PLANT_ROLES as usize];
        }
        anyhow::ensure!(e.shapes_from as usize == self.shapes.len(), "shapes arrive in id order ({} after {})", e.shapes_from, self.shapes.len());
        for s in &e.shapes {
            let cells: Vec<GpuCell> = s.cells.iter().map(|c| GpuCell { offset: c.offset, tag: c.tag, material: c.material, rank: c.rank }).collect();
            self.shapes.push(&cells, s.top, s.fruit)?;
        }
        let mut whole = Vec::new();
        let mut lanes = LaneLists::default();
        for (lane, list, dst) in [
            (Lane::Material, e.material, &mut lanes.material),
            (Lane::Water, e.fields.water, &mut lanes.water),
            (Lane::Pore, e.fields.pore, &mut lanes.pore),
        ] {
            if list.whole {
                whole.push((lane, list.vals));
            } else {
                *dst = LaneList { cells: list.cells, vals: list.vals };
            }
        }
        let rows: Vec<(u32, VoxelStyle)> = e.rows.iter().map(|(k, row)| (*k, voxel_style(row))).collect();
        self.count_roles(&rows);
        let v = Version {
            carried: false,
            lanes,
            whole: Vec::new(),
            marks: MarkList { cells: e.marks.cells, words: e.marks.words },
            marks_whole: e.marks.whole,
            upserts: e.upserts.iter().map(|r| bytemuck::cast(*r)).collect(),
            removes: e.removes,
            instances_whole: e.instances_whole,
            rows,
            boxes: e.boxes,
            epoch: e.epoch,
            tick: e.tick,
            glow: e.glow,
        };
        if e.whole {
            // A load: the lanes go up in slices, then everything else of it applies.
            self.pending.clear();
            let d = self.world.dims().2;
            self.load = Some(Load { lanes: whole, lane: 0, at: 0, sky_z: if self.sky.is_some() { 0 } else { d }, compose: 0, dirty_all: false });
            self.pending.push_back(Version { carried: true, ..v });
        } else {
            self.pending.push_back(Version { whole, ..v });
        }
        Ok(())
    }

    /// The lanes' next slices of a load, at most [`LOAD_SLICE`] bytes; whether they are all up.
    fn load_lanes(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, up: &mut Upload<'_>, sky: Option<&wgpu::Texture>) -> Result<bool> {
        let (w, h, d) = self.world.dims();
        let Some(load) = self.load.as_mut() else { return Ok(true) };
        if std::mem::take(&mut load.dirty_all) {
            self.world.dirty_all(encoder, up)?;
        }
        let mut budget = load_slice();
        while budget > 0 && load.lane < load.lanes.len() {
            let (lane, bytes) = &load.lanes[load.lane];
            let n = (bytes.len() - load.at).min(budget);
            let slice = WholeSlice::Byte { lane: *lane, first: load.at as u32, bytes: &bytes[load.at..load.at + n] };
            self.world.upload_whole(gpu, encoder, up, &[slice])?;
            budget -= n;
            load.at += n;
            if load.at >= bytes.len() {
                load.lane += 1;
                load.at = 0;
            }
        }
        // The live sky plane reads as open sky until the whole bake lands.
        if let Some(plane) = sky {
            let slab = (w * h) as usize;
            let per = (load_slice() / slab.max(1)).max(1) as u32;
            if load.sky_z < d {
                let z1 = (load.sky_z + per).min(d);
                let open = vec![255u8; slab * (z1 - load.sky_z) as usize];
                up.texture(
                    encoder,
                    plane,
                    wgpu::Origin3d { x: 0, y: 0, z: load.sky_z },
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: z1 - load.sky_z },
                    1,
                    &open,
                )?;
                load.sky_z = z1;
            }
        }
        let done = load.lane >= load.lanes.len() && load.sky_z >= d;
        if done && load.compose == 0 && !load.lanes.is_empty() {
            load.lanes = Vec::new();
            // Every brick, at the budget, and one frame over for what the life bins dirty.
            load.compose = self.world.bricks().div_ceil(COMPOSE_BUDGET) + 1;
        }
        Ok(done)
    }

    /// The versions carried, applied in order.
    fn apply(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, up: &mut Upload<'_>) -> Result<usize> {
        let mut n = 0;
        while self.pending.front().is_some_and(|v| v.carried) {
            let v = self.pending.pop_front().expect("a version");
            if !v.whole.is_empty() || v.marks_whole {
                // What came before goes first: a whole list replaces it.
                self.world.record_apply(gpu, encoder, up)?;
            }
            self.terrain_pending |= !v.whole.is_empty() || v.marks_whole || !v.marks.cells.is_empty()
                || !v.lanes.material.cells.is_empty() || !v.lanes.water.cells.is_empty() || !v.lanes.pore.cells.is_empty();
            self.terrain_moved |= !v.lanes.material.cells.is_empty() || v.whole.iter().any(|(l, _)| *l == Lane::Material);
            for (lane, bytes) in &v.whole {
                self.world.upload_whole(gpu, encoder, up, &[WholeSlice::Byte { lane: *lane, first: 0, bytes }])?;
            }
            self.occupancy.marks(v.marks_whole, &v.marks.cells, &v.marks.words);
            if v.marks_whole {
                self.world.clear_marks(encoder, up)?;
            }
            self.world.stage(&v.lanes, &MarkList::default())?;
            for (cells, words) in v.marks.cells.chunks(LIST_CAP).zip(v.marks.words.chunks(LIST_CAP)) {
                self.world.stage(&LaneLists::default(), &MarkList { cells: cells.to_vec(), words: words.to_vec() })?;
            }
            if self.shapes.len() > self.shapes_sent {
                let at = std::time::Instant::now();
                self.life.set_shapes(gpu, &self.shapes)?;
                self.shapes_sent = self.shapes.len();
                self.shapes_ms += at.elapsed().as_secs_f64() * 1e3;
            }
            if v.instances_whole {
                let mut all: Vec<u32> = self.live.drain().map(|(slot, _)| slot).collect();
                all.sort_unstable();
                self.life.remove(&all);
            }
            self.life.colour_rows(&v.rows);
            self.life.upsert(&v.upserts);
            for r in &v.upserts {
                self.live.insert(r.slot, r.stand_id());
            }
            self.life.remove(&v.removes);
            for s in &v.removes {
                self.live.remove(s);
            }
            self.terrain.merge(v.boxes);
            if v.glow.is_some() {
                self.mark_glow = v.glow;
            }
            self.epoch = v.epoch;
            self.shown_tick = v.tick;
            n += 1;
        }
        self.world.record_apply(gpu, encoder, up)?;
        Ok(n)
    }

    /// **One frame of the GPU world**, submitted at once (module header). `carried`: this
    /// frame's upload carried the renderer's waiting pack (the flip). `core`: the free camera's
    /// render core, when there is one. `now`: the frame clock, seconds.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn frame(
        &mut self, gpu: &Arc<Gpu>, renderer: &mut VoxelRenderer, mut core: Option<&mut RenderCore>,
        carried: bool, now: f64, uploads: &mut Option<Finishing>, finish: &mut PictureFinish,
        plants_ready: impl FnOnce(&Arc<Vec<super::PlantSlot>>),
    ) -> Result<FeedFrame> {
        let mut out = FeedFrame::default();
        // APP-STALL: this frame's CPU time, metered (`feed_cpu`) under CUBARIUM_FRAME_LOG.
        let metered = cpu_meter_on();
        let began = std::time::Instant::now();
        // FEED-STEP: a picture between two ticks with nothing arriving records nothing.
        let busy = self.tick_busy(carried, renderer);
        if busy.is_none() {
            return Ok(self.idle_frame(gpu, renderer, core, began, metered, plants_ready));
        }
        self.idle = false;
        self.busy = busy.unwrap_or_default();
        #[cfg(test)]
        {
            self.no_idle = false;
        }
        // PRESENT-PACE: a revision the thread finished comes back before this frame's steps
        // (which publish it first); its error, if it had one, is this frame's, after the submit.
        let mut away_failed = Ok(());
        if let Some(w) = &self.revisions
            && let Some((work, result)) = w.take_back()
        {
            self.life.bring_back(work);
            away_failed = result;
        }
        let mut waited_ms = 0.0;
        if carried {
            for v in self.pending.iter_mut() {
                v.carried = true;
            }
        }
        let mut ring = self.ring.take().context("the feed's upload ring is in use")?;
        // The slots' map callbacks run on a device poll (never waits).
        if let Err(e) = gpu.poll_now() {
            self.ring = Some(ring);
            return Err(e);
        }
        ring.reclaim_completed();
        if ring.available().is_none() {
            // Every slot's frame still running (the GPU frames behind): this frame's work may
            // be a flip and must not be skipped, so wait for them (bounded).
            let waited = gpu.wait_off_frame(None, std::time::Duration::from_secs(5));
            waited_ms = began.elapsed().as_secs_f64() * 1e3;
            ring.reclaim_completed();
            if let Err(e) = waited {
                self.ring = Some(ring);
                return Err(e);
            }
        }
        let Some(slot) = ring.available() else {
            self.ring = Some(ring);
            return Ok(out);
        };
        let planes = renderer.feed_planes();
        let lit = renderer.params().lit;
        let mut encoder = gpu.encoder("render feed");
        // There may be zero or several completed feeds between pictures.
        // Drain on every submission, even in tools which never read the meter.
        let period = f64::from(gpu.queue.get_timestamp_period()) * 1e-6;
        self.timed.clear();
        self.timed.extend(self.timing.take_completed().map(|(stamps, aux)| {
            let ms = std::array::from_fn(|i| stamps[i + 1].saturating_sub(stamps[i]) as f64 * period);
            let span_ms = [stamps[0] as f64 * period, stamps[FEED_STAMPS as usize - 1] as f64 * period];
            FeedTimes { ms, span_ms, scrub_fixed_texels: aux[0], plant_cells: aux[1] }
        }));
        let stamps = self.timing.begin(gpu, FEED_STAMPS);
        // FINISH-ASIDE: with helpers, the part recorded by [`FEED_CUT`] goes to one to finish.
        let aside = finish.aside.clone();
        let mut parts: Vec<Finishing> = Vec::new();
        let mut k = 0u32;
        // The CPU clock at each GPU stamp (ms from `began`): the stages between them.
        let mut laps: Vec<f64> = Vec::new();
        let mut mark = |encoder: &mut wgpu::CommandEncoder| {
            if metered && k < FEED_STAMPS {
                laps.push(began.elapsed().as_secs_f64() * 1e3);
            }
            if let Some(f) = &stamps
                && k < FEED_STAMPS
            {
                f.stamp(encoder, k);
            }
            if k == FEED_CUT && let Some(a) = &aside {
                let done = std::mem::replace(encoder, gpu.encoder("render feed"));
                parts.push(a.finish(done));
            }
            k += 1;
        };
        let mut up = match ring.begin(gpu, slot) {
            Ok(up) => up,
            Err(e) => {
                // A slot that would not map: a ring afresh for the next frame.
                self.ring = Some(UploadRing::new(gpu, RING_SLOT, RING_SLOTS));
                return Err(e);
            }
        };
        let mut expand_ms = 0.0;
        let mut glow_at_ms = 0.0;
        let mut glow_reused = false;
        let mut new_tick = true;
        let mut sw = StageWork::default();
        // A partial load or failed recording must leave no reusable texture.
        let mut glow_from = self.glow_from.take();
        self.shapes_ms = 0.0;
        let recorded = (|| -> Result<()> {
            mark(&mut encoder);
            let lanes_up = match self.load.is_some() {
                true => {
                    let sky_plane = self.sky.is_some().then(|| renderer.sky_texture());
                    self.load_lanes(gpu, &mut encoder, &mut up, sky_plane)?
                }
                false => true,
            };
            sw.ran[0] = self.load.is_some();
            if lanes_up {
                out.applied = self.apply(gpu, &mut encoder, &mut up)?;
            }
            sw.ran[0] |= out.applied > 0;
            sw.why[0] = if self.load.is_some() { "load" } else if out.applied > 0 { "apply" } else { "" };
            mark(&mut encoder);
            // The life clock: the frame clock from the records' epoch. FEED-STEP: under
            // `[light] life_step = "tick"` the picture clock held from the first picture that
            // showed the newest world tick (`life_now`): a changing record's cells, colours,
            // glow and fades, the mark ramps and vine fades, and the plant draw's times follow
            // it; the sway, the animals' emitters and everything outside the feed keep `now`.
            let (life_now, tick) = self.life_now(now, || renderer.emit_gains());
            new_tick = tick;
            let tick_step = self.life_step == LifeStep::Tick;
            let clock = (life_now - self.epoch) as f32;
            // FEED-STEP: at a held clock with no version applied an expiry finds nothing new
            // (it settled or queued every record due at that clock already): not scanned again.
            if !tick_step || tick || out.applied > 0 {
                self.life.expire(clock);
            }
            if lanes_up && !self.life.staging_revision() && self.fine_next.is_some() {
                self.fine_building = self.fine_next.take();
            }
            let expand_at = std::time::Instant::now();
            self.life.set_revision_frame_budget(Some(plant_budget(self.other_ms)));
            self.life.advance_expansion(gpu, &mut encoder, None)?;
            sw.ran[1] = self.life.advanced();
            sw.why[1] = self.life.advance_why();
            expand_ms = expand_at.elapsed().as_secs_f64() * 1e3;
            if !self.life.staging_revision() && self.fine_building.is_some() {
                self.fine_plants = self.fine_building.take();
            }
            mark(&mut encoder);
            if !lanes_up {
                // The light pages publish against the whole mark lane, so only once the load
                // is up; until then this frame's dirty pages wait (a revision or a fade's end
                // landing mid-load would otherwise never reach its pages).
                self.occupancy.carry(&self.life);
                return Ok(());
            }
            // Only now do we know which revision's slots the picture will see.
            // While the rest of the feed records, a helper may test those roots.
            if !self.withholds() && let Some(rows) = &self.fine_plants {
                plants_ready(rows);
            }
            // Publish the front revision’s canopy and cell bytes before its light pages.
            if planes.life && lit {
                if std::mem::take(&mut self.terrain_moved) {
                    glow_from = None;
                    self.life.record_glow_terrain(gpu, &mut encoder, self.world.terrain(), self.solid)?;
                    sw.glow_terrain = true;
                }
                let canopy = self.life.record_canopy(gpu, &mut encoder, clock, None)?;
                sw.canopy = canopy.jobs;
                sw.why[2] = if sw.glow_terrain { "terrain" } else { canopy.why };
                if canopy.rebuilt {
                    let (cw, ch) = renderer.params().canopy_extent();
                    copy_plane(&mut encoder, &canopy.buffer, renderer.canopy_texture(), (cw, ch, 1), 8);
                }
            }
            mark(&mut encoder);
            sw.bytes = self.life.record_plant_bytes(gpu, &mut encoder)?;
            let pages = self.occupancy.record(gpu, &mut encoder, &self.life, self.world.marks())?;
            sw.pages = pages;
            self.life.set_glow_occupancy(self.occupancy.view());
            renderer.set_plant_light(gpu, self.occupancy.texture(), self.occupancy.resolved());
            let volume = renderer.volume_texture();
            // FEED-PACE: the scrub checks a lap after the lanes last moved, and the compose runs
            // while a dirty bit may be set (the scrub's own among them); else neither.
            // FEED-STEP: under `life_step = "tick"` the scrub steps on the pictures that show
            // a new tick only (a lap takes as many ticks as it took pictures).
            if self.world.scrub_owed() && new_tick {
                self.world.record_scrub(gpu, &mut encoder, &mut up, volume, None, None, SCRUB)?;
                sw.scrub = SCRUB;
            }
            if self.world.compose_owed() {
                self.world.record_compose(gpu, &mut encoder, &mut up, volume, None, None, COMPOSE_BUDGET)?;
                sw.compose = true;
            } else {
                self.world.skip_compose(&mut encoder);
            }
            mark(&mut encoder);
            if std::mem::take(&mut self.terrain_pending) {
                self.compose_tail = self.world.bricks().div_ceil(COMPOSE_BUDGET);
            } else {
                self.compose_tail = self.compose_tail.saturating_sub(1);
            }
            let loading = match self.load.as_mut() {
                Some(l) => {
                    l.compose = l.compose.saturating_sub(1);
                    l.compose > 0
                }
                None => false,
            };
            let whole = !loading && self.load.take().is_some();
            out.loaded = whole;
            self.occupancy.resolve(gpu, &mut encoder, &self.world, volume, renderer.canopy_texture(),
                lit, &self.life.last_plant_update().dirty_columns, whole,
                core.as_ref().map(|c| c.bricks()), &mut up)?;
            sw.resolve = whole || self.world.composed_live() || pages > 0 || !self.life.last_plant_update().dirty_columns.is_empty();
            sw.why[3] = if sw.bytes { "bytes" } else if pages > 0 { "pages" } else if sw.scrub > 0 { "scrub" } else if sw.compose { "dirty" } else { "" };
            sw.why[4] = if whole { "load" } else if self.world.composed_live() { "compose" } else if pages > 0 { "pages" }
                else if sw.resolve { "columns" } else { "" };
            if let Some(core) = core.as_mut() {
                if !loading {
                    let cols = self.world.take_columns();
                    let terrain = std::mem::take(&mut self.terrain);
                    let change = match (&cols.material, &terrain) {
                        (Columns::All, _) | (_, CoreTerrain::Whole) => TerrainChange::Unknown,
                        (_, CoreTerrain::Nothing) => TerrainChange::None,
                        (_, CoreTerrain::Boxes(b)) => TerrainChange::Cells(b),
                    };
                    let water = match &cols.water {
                        Columns::All => None,
                        Columns::Listed(t) => Some(t.as_slice()),
                    };
                    core.feed_columns(water, change);
                    if !whole && let Some(sky) = self.sky.as_mut() {
                        sky.bake_columns(&cols.sky);
                    }
                }
            } else if !loading {
                // No core: it builds its bricks and water whole when it is made.
                let cols = self.world.take_columns();
                self.terrain = CoreTerrain::Nothing;
                if !whole && let Some(sky) = self.sky.as_mut() {
                    sky.bake_columns(&cols.sky);
                }
            }
            // FEED-PACE: the roof only after a material record (or a load) marked its bricks.
            if planes.roof && !loading && (self.world.take_roof_owed() || whole) {
                self.world.record_roof(gpu, &mut encoder, &mut up, renderer.roof_texture(), whole)?;
                sw.roof = true;
                if sw.why[4].is_empty() {
                    sw.why[4] = "roof";
                }
            }
            mark(&mut encoder);
            if let Some(sky) = self.sky.as_mut() {
                if whole {
                    sky.bake_whole();
                }
                if !loading {
                    let step = sky.bake_step(gpu, &mut encoder, &mut up, &self.world, renderer.sky_texture(), SKY_FRAME_STEPS)?;
                    out.sky_swapped = step.swapped;
                    (sw.sky_groups, sw.sky_words) = (step.region_groups, step.words);
                }
                sw.sky_whole = sky.baking_whole();
                sw.why[5] = if sw.sky_words > 0 { "whole" } else if sw.sky_groups > 0 { "region" } else { "" };
            }
            mark(&mut encoder);
            // The glow, the emitter table and what the plant pass draws, on the frame clock.
            if planes.life {
                let gains = renderer.emit_gains();
                let revision = self.life.published_revision();
                // FEED-PACE: what moved this frame. The life's cells and records move only by
                // a version applied or an expansion (a batch, a revision's publish); the
                // plant cells' glow, colours and sizes follow the frame clock only while a
                // record is changing (`LifeFeed::changing`; a settled one draws as it stands).
                // FEED-STEP: under `tick`, only an expansion that may have changed what the front
                // draws (a batch, a publish, a replay; not a fork or a staging revision's steps)
                // moves the life (`LifeFeed::front_moved`).
                let life_moved = out.applied > 0 || if tick_step { self.life.front_moved() } else { self.life.advanced() };
                let moved_why = if out.applied > 0 { "apply" } else { "expand" };
                let clock_same = glow_from.as_ref().is_some_and(|l| l.clock == life_now.to_bits());
                let clocked = !clock_same && self.life.changing() > 0;
                let lists_same = glow_from.as_ref().is_some_and(|l| l.same_lists(self.mark_glow.as_ref(), &self.animal_emitters));
                let mut hosts_moved = false;
                if !(lists_same && clock_same) {
                    // The mark ramps, vine fades and animal emitters at this clock: set again
                    // only when they give other lists than the last frame's.
                    let at = std::time::Instant::now();
                    let (sources, cells) = match &self.mark_glow {
                        Some(g) => {
                            let (mut sources, cells) = g.at(life_now);
                            sources.extend_from_slice(&self.animal_emitters);
                            (sources, cells)
                        }
                        None => Default::default(),
                    };
                    let same = glow_from.as_ref().is_some_and(|l| l.sources == sources && l.cells == cells);
                    if !same && self.mark_glow.is_some() {
                        self.life.mark_emitters(&sources);
                        self.life.vine_fades(&cells);
                    }
                    hosts_moved = !same;
                    let volume = glow_from.take().filter(|_| same).and_then(|l| l.volume);
                    glow_from = Some(GlowFrom {
                        marks: self.mark_glow.clone(), animals: self.animal_emitters.clone(),
                        clock: life_now.to_bits(), volume, sources, cells,
                    });
                    glow_at_ms = at.elapsed().as_secs_f64() * 1e3;
                }
                // FEED-STEP: under `tick` the glow volume takes the candle gains of the tick's
                // first picture (the light the glowcaps cast follows the tick).
                let glow_gains = match (&self.stepped, tick_step) {
                    (Some(s), true) => s.gains.clone(),
                    _ => gains.clone(),
                };
                glow_reused = lit && !clocked && !life_moved
                    && glow_from.as_ref().is_some_and(|l| l.same_volume(out.applied, pages, revision, &glow_gains));
                if lit && !glow_reused {
                    let glow = self.life.record_glow(gpu, &mut encoder, clock, &glow_gains)?;
                    copy_plane(&mut encoder, &glow, renderer.glow_texture(), renderer.params().glow_extent(), 4);
                    sw.glow = true;
                    sw.why[6] = if life_moved { moved_why } else if clocked { "clock" } else if hosts_moved { "hosts" }
                        else if pages > 0 { "pages" } else {
                            match glow_from.as_ref().and_then(|l| l.volume.as_ref()) {
                                None => "first",
                                Some((r, _)) if *r != revision => "publish",
                                Some(_) => "gains",
                            }
                        };
                }
                mark(&mut encoder);
                // FEED-PACE: the emitter table (changing cells' sizes at the clock, the host
                // entries) is the held one when none of those moved.
                if life_moved || hosts_moved || self.emit_at != Some(life_now.to_bits()) {
                    let emit = self.life.record_emit_table(gpu, &mut encoder, clock)?;
                    sw.emit_cap = emit.cap;
                    sw.why[7] = if life_moved { moved_why } else if hosts_moved { "hosts" } else { "clock" };
                    renderer.feed_emit(gpu, &mut encoder, &mut up, &emit.table, emit.cap, emit.view)?;
                    self.emit_at = Some(life_now.to_bits());
                }
                mark(&mut encoder);
                if let Some(wind) = renderer.life_wind() {
                    // PLANT-MV: last picture's tips beside this picture's while the core's resolve
                    // is FSR's with object motion (from the next draw made: a held draw keeps its
                    // serial, which the plant pass reads as "the sway did not move").
                    self.life.set_previous_tips(core.as_ref().is_some_and(|c| c.object_motion()));
                    // FEED-PACE: the slot planes (colours at the clock, the sway in the breeze,
                    // the candle gains) are the held draw's when none of those moved.
                    // FEED-STEP: under `tick` a calm breeze keys as one draw at any picture clock.
                    let key = (life_now.to_bits(), if tick_step { sway_key(wind) } else { wind }, gains.clone());
                    if life_moved || self.draw.is_none() || self.drawn.as_ref() != Some(&key) {
                        sw.why[8] = match &self.drawn {
                            _ if life_moved => moved_why,
                            None => "first",
                            _ if self.draw.is_none() => "first",
                            Some(d) if d.0 != key.0 => "clock",
                            Some(d) if d.1 != key.1 => "sway",
                            Some(_) => "gains",
                        };
                        let draw = self.life.record_draw(gpu, &mut encoder, clock, &wind, &gains)?;
                        sw.draw = true;
                        self.draw = Some(draw);
                        self.drawn = Some(key);
                    }
                    if let Some(core) = core.as_mut() {
                        core.set_life_draw(self.draw.clone());
                    }
                }
                if let Some(last) = &mut glow_from {
                    last.volume = lit.then_some((revision, glow_gains));
                }
                self.glow_from = glow_from;
            }
            Ok(())
        })();
        // Every stamp written (a stage skipped: none of its time), the counters beside them.
        for _ in 0..FEED_STAMPS {
            mark(&mut encoder);
        }
        if let Some(f) = stamps {
            self.world.copy_scrub_fixed(&mut encoder, f.read_buffer(), f.aux_offset());
            self.life.copy_cell_total(&mut encoder, f.read_buffer(), f.aux_offset() + 4);
            self.timing.finish(&mut encoder, f);
        }
        up.finish(&mut encoder);
        // Submitted whatever happened: what was recorded has advanced (the scatter's batches,
        // the sky's cursor) and must run.
        let recorded_ms = began.elapsed().as_secs_f64() * 1e3;
        sw.ran[2] = sw.glow_terrain || sw.canopy > 0;
        sw.ran[3] = sw.bytes || sw.pages > 0 || sw.scrub > 0 || sw.compose;
        sw.ran[4] = sw.resolve || sw.roof;
        sw.ran[5] = sw.sky_groups > 0 || sw.sky_words > 0;
        sw.ran[6] = sw.glow;
        sw.ran[7] = sw.emit_cap > 0;
        sw.ran[8] = sw.draw;
        for (i, &r) in sw.ran.iter().enumerate() {
            if r { self.stage_runs[i] += 1 } else { self.stage_skips[i] += 1 }
        }
        self.last = sw;
        let finish_ms;
        if finish.aside.is_none() {
            let commands = encoder.finish();
            finish_ms = began.elapsed().as_secs_f64() * 1e3 - recorded_ms;
            finish.meter.finished_here();
            let uploads = uploads.take().map(|u| finish.join(u));
            gpu.queue.submit(uploads.into_iter().chain([commands]));
        } else {
            // FINISH-ASIDE: the last part finished here while the helpers finish the upload and
            // the first part; then all submitted as one, as today (an invalid part has wgpu
            // refuse the submission whole, as it refused today's one buffer). The last finish
            // and the submit in scopes of their own: their faults come after the helpers'.
            let scope = FaultScope::open(&gpu.device);
            let commands = encoder.finish();
            let last = scope.end();
            finish.meter.finished_here();
            let earlier: Vec<_> = uploads.take().into_iter().chain(parts).map(|p| finish.join(p)).collect();
            finish.note(last);
            finish_ms = began.elapsed().as_secs_f64() * 1e3 - recorded_ms;
            let scope = FaultScope::open(&gpu.device);
            gpu.queue.submit(earlier.into_iter().chain([commands]));
            finish.note(scope.end());
        }
        self.submits += 1;
        self.other_ms = (began.elapsed().as_secs_f64() * 1e3 - expand_ms).max(0.0);
        if metered {
            let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            // APP-STALL-2: the plant work's named CPU parts within the laps.
            let parts: serde_json::Map<String, serde_json::Value> = LifeFeed::take_cpu_parts().into_iter()
                .map(|(k, ms)| (k.to_string(), serde_json::json!(ms))).collect();
            eprintln!("RENDER_METER {}", serde_json::json!({"event":"feed_cpu","wall_s":wall_s,"wait_ms":waited_ms,"laps":laps,
                "recorded_ms":recorded_ms,"ms":began.elapsed().as_secs_f64() * 1e3,"parts":parts,
                "finish_ms":finish_ms,"shapes_ms":self.shapes_ms,"shapes":self.shapes.len(),"shape_words":self.shapes.words_len(),
                "glow_at_ms":glow_at_ms,"glow_reused":glow_reused,"applied":out.applied,"tick":self.shown_tick,
                "changing":self.life.changing(),"staging":self.life.staging_revision(),
                "life_step":self.life_step.name(),"idle":false,"busy":self.busy,"new_tick":new_tick,
                "work":{"ran":sw.ran.map(u8::from),"why":sw.why,"glow_terrain":sw.glow_terrain,"canopy_jobs":sw.canopy,"bytes":sw.bytes,
                    "pages":sw.pages,"scrub":sw.scrub,"compose":sw.compose,"resolve":sw.resolve,"roof":sw.roof,
                    "sky_groups":sw.sky_groups,"sky_words":sw.sky_words,"sky_whole":sw.sky_whole,"glow":sw.glow,
                    "emit_cap":sw.emit_cap,"draw":sw.draw,"runs":self.stage_runs,"skips":self.stage_skips}}));
        }
        self.ring = Some(ring);
        recorded?;
        away_failed?;
        self.applied += out.applied as u64;
        // Give the revision thread its steps immediately after a successful
        // submission, before joining any visibility work. Skips returned above.
        self.hand_revision(gpu);
        Ok(out)
    }

    /// Timings that were ready at the start of this submission, once each.
    pub(super) fn take_times(&mut self) -> impl Iterator<Item = FeedTimes> + '_ {
        self.timed.drain(..)
    }

    /// RF-SWITCH 4b (tests): the last expansion's cells' instance slots, read back (waits).
    #[cfg(test)]
    pub(super) fn expanded_slots(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        Ok(self.life.read(gpu)?.cells.iter().map(|c| c[1] & 0x7FFFF).collect())
    }

    /// The compose may still be working off the last versions (tests, [`Self::settled`]).
    pub(super) fn owed_compose(&self) -> bool {
        self.compose_tail > 0 || self.load.is_some()
    }

    /// Shapes the library holds: the next `shapes_from` (tests).
    #[cfg(test)]
    pub(super) fn shapes_held(&self) -> u32 {
        self.shapes.len() as u32
    }

    /// Every version staged has been applied and composed (tests, and
    /// [`super::hosted::Hosted::read_volume`]).
    pub(super) fn settled(&self) -> bool {
        self.applied == self.staged && !self.withholds() && !self.owed_compose()
    }

    /// The GPU lanes read back (tests; waits on the device).
    #[cfg(test)]
    pub(super) fn read_lanes(&self, gpu: &Gpu) -> Result<(Vec<u32>, Vec<u32>)> {
        Ok((self.world.read_terrain(gpu)?, self.world.read_marks(gpu)?))
    }
}

/// `src`'s plane of `extent` texels, `bpp` bytes each, rows packed (x fastest, then y, then
/// z), into `dst`: one copy when a row is 256-byte aligned, else a copy a row.
fn copy_plane(encoder: &mut wgpu::CommandEncoder, src: &wgpu::Buffer, dst: &wgpu::Texture, (w, h, d): (u32, u32, u32), bpp: u32) {
    let row = w * bpp;
    let aligned = row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT == 0;
    let copy = |encoder: &mut wgpu::CommandEncoder, offset: u64, origin: wgpu::Origin3d, size: wgpu::Extent3d| {
        // A single row's copy names no row pitch (an unaligned one is refused).
        let layout = match aligned {
            true => wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(row), rows_per_image: Some(size.height) },
            false => wgpu::TexelCopyBufferLayout { offset, bytes_per_row: None, rows_per_image: None },
        };
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo { buffer: src, layout },
            wgpu::TexelCopyTextureInfo { texture: dst, mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
            size,
        );
    };
    if aligned {
        copy(encoder, 0, wgpu::Origin3d::ZERO, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d });
        return;
    }
    for z in 0..d {
        for y in 0..h {
            let offset = u64::from((z * h + y) * row);
            copy(encoder, offset, wgpu::Origin3d { x: 0, y, z }, wgpu::Extent3d { width: w, height: 1, depth_or_array_layers: 1 });
        }
    }
}

/// PRESENT-PACE: **the thread a split plant revision steps on** (`plant_revision.rs`). The
/// presenter hands it the revision forked in a frame and, each frame after, that frame's
/// canopy clock (a tick); it runs one tick's steps at a time, into an encoder of its own
/// submitted before it hands the revision back planned. Ticks it could not keep up with
/// fold into one (their steps' budgets are the frames', not owed). Its waits end at a tick,
/// a shutdown, or a second; dropping it joins it after at most the tick it is on.
struct RevisionWorker {
    inner: std::sync::Arc<WorkerInner>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct WorkerInner {
    slot: std::sync::Mutex<WorkerSlot>,
    cv: std::sync::Condvar,
}

#[derive(Default)]
struct WorkerSlot {
    #[cfg(test)]
    before_steps: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(test)]
    after_steps: Option<std::sync::mpsc::Sender<()>>,
    work: Option<RevisionWork>,
    tick: Option<f32>,
    back: Option<(RevisionWork, Result<()>)>,
    quit: bool,
}

impl RevisionWorker {
    fn start(gpu: std::sync::Arc<Gpu>, budget_ms: f64) -> Result<RevisionWorker> {
        let inner = std::sync::Arc::new(WorkerInner::default());
        let worker = inner.clone();
        let thread = std::thread::Builder::new()
            .name("cubarium-plant-revision".into())
            .spawn(move || revision_main(&worker, &gpu, budget_ms))
            .context("spawning the plant revision thread")?;
        Ok(RevisionWorker { inner, thread: Some(thread) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, WorkerSlot> {
        self.inner.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A revision forked this frame (`work`), and this frame's tick at canopy clock `clock`.
    fn hand(&self, work: Option<RevisionWork>, clock: f32) {
        let mut s = self.lock();
        if work.is_some() {
            s.work = work;
        }
        s.tick = Some(clock);
        self.inner.cv.notify_all();
    }

    /// The revision, back: planned, or stopped by an error (it steps on the presenter then).
    fn take_back(&self) -> Option<(RevisionWork, Result<()>)> {
        self.lock().back.take()
    }

    /// FEED-STEP: a revision is back to take ([`Self::take_back`] would give it).
    fn has_back(&self) -> bool {
        self.lock().back.is_some()
    }
}

impl Drop for RevisionWorker {
    fn drop(&mut self) {
        self.lock().quit = true;
        self.inner.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn revision_main(inner: &WorkerInner, gpu: &Gpu, budget_ms: f64) {
    let mut s = inner.slot.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if s.quit {
            return;
        }
        let (Some(clock), true) = (s.tick, s.work.is_some()) else {
            s = inner.cv.wait_timeout(s, std::time::Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            continue;
        };
        s.tick = None;
        let mut work = s.work.take().expect("a revision");
        #[cfg(test)]
        let before_steps = s.before_steps.take();
        drop(s);
        #[cfg(test)]
        if let Some(checkpoint) = before_steps { checkpoint(); }
        let began = std::time::Instant::now();
        let mut encoder = gpu.encoder("plant revision steps");
        let stepped = work.step_frame(gpu, &mut encoder, clock, Some(budget_ms));
        // Submitted whatever happened (what was recorded advanced the revision), and before
        // the revision goes back: its publish is recorded after every step's commands.
        let submitted = gpu.check_alive().map(|()| {
            gpu.queue.submit([encoder.finish()]);
        });
        if cpu_meter_on() {
            let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            // The steps' named parts on this thread (the presenter's `feed_cpu` no longer has them).
            let parts: serde_json::Map<String, serde_json::Value> = LifeFeed::take_cpu_parts().into_iter()
                .map(|(k, ms)| (k.to_string(), serde_json::json!(ms))).collect();
            eprintln!("RENDER_METER {}", serde_json::json!({"event":"plant_steps","wall_s":wall_s,
                "ms":began.elapsed().as_secs_f64() * 1e3,"planned":work.planned(),"parts":parts}));
        }
        s = inner.slot.lock().unwrap_or_else(|e| e.into_inner());
        match stepped.and_then(|planned| submitted.map(|()| planned)) {
            Ok(false) => s.work = Some(work),
            Ok(true) => s.back = Some((work, Ok(()))),
            Err(e) => s.back = Some((work, Err(e))),
        }
        #[cfg(test)]
        if let Some(done) = &s.after_steps { let _ = done.send(()); }
    }
}

/// APP-STALL: the GPU world's frames print their CPU time (`feed_cpu` RENDER_METER events:
/// the whole, the wait for a ring slot, and the clock at each GPU stamp, whose stages are the
/// apply, the plant expansion, the canopy, the compose, the resolve and roof, the sky, the glow,
/// the emitter table and the plant draw) only under CUBARIUM_FRAME_LOG, as the presenter's do.
fn cpu_meter_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FRAME_LOG").is_some())
}

#[test]
fn paused_glow_reuse_requires_the_same_sources_and_published_light() {
    let marks = Arc::new(super::encode::MarkGlow::default());
    let animals: Arc<[_]> = Arc::from([([3, 2, 1], [0.5, 0.5, 0.0])]);
    let now = 10.0_f64;
    let gains = [1.0, 0.75_f32];
    let mut last = GlowFrom {
        marks: Some(marks.clone()), animals: animals.clone(), clock: now.to_bits(),
        volume: Some((7, gains.to_vec())), sources: Vec::new(), cells: Vec::new(),
    };
    assert!(last.same_sources(&marks, &animals, now));
    assert!(last.same_volume(0, 0, 7, &gains));
    assert!(!last.same_sources(&marks, &animals, now.next_up()), "ramps use the full clock");
    assert!(!last.same_sources(&marks, &Arc::default(), now), "an animal disappeared");
    assert!(!last.same_sources(&Arc::default(), &animals, now), "replacement mark list");
    assert!(!last.same_volume(1, 0, 7, &gains), "version with terrain edits");
    assert!(!last.same_volume(0, 1, 7, &gains), "a claim page changed");
    assert!(!last.same_volume(0, 0, 8, &gains), "a staged revision arrived");
    assert!(!last.same_volume(0, 0, 7, &[1.0, gains[1].next_up()]), "candle gain changed");
    last.volume = None;
    assert!(!last.same_volume(0, 0, 7, &gains), "the previous frame was unlit");
}

#[cfg(test)]
#[path = "tests/feed_world.rs"]
pub(super) mod tests;
