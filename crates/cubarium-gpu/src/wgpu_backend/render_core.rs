//! RENDER-CORE: the colony game's free-camera render path, beside the slab walk (Wrysk,
//! 2026-10-19, `design/colony-sim-roadmap-2026-10-19.md` §8 Q9). Smooth and antialiased,
//! today's colour and edge rules, no low-res pixel path.
//!
//! It draws the walk's own world inputs ([`VoxelRenderer::world_inputs`]) from a
//! [`camera::CoreCamera`], so a renderer that has drawn a frame can be looked at from
//! anywhere; the walk itself is untouched. The main stages mix compute and raster passes
//! (`shaders/rcore*.wgsl` and `shaders/mesh*.wgsl`):
//!
//! 1. **primary**: one ray at each pixel's centre, a DDA over the cells that skips empty
//!    16^3 and 4^3 bricks ([`RenderCore::rebuild_bricks`], [`RenderCore::update_tiles`]);
//!    the sun march skips over the same bricks. Writes [`CoreOutputs`]. Or the mesh primary
//!    ([`Primary::Mesh`]), which writes the same outputs from rastered chunk meshes.
//! 2. **flag** (the ray primary): copies the colour to the final colour and lists the pixels
//!    whose 3x3 neighbourhood differs by more than [`Antialias::Adaptive`]'s threshold.
//! 3. **refine** (indirect, the ray primary): those pixels' other eight 3x3 samples, averaged
//!    into the final colour, so a listed pixel is a 3x3 supersample and the rest their centre
//!    ray.
//! 4. **life** (RC-LIFE, [`life`]): the plant pass and the animals, rastered from the camera
//!    over the final colour (with the water on, into a layer of their own that the water
//!    composes), depth-tested against the core's depth ([`CoreLook::life`]).
//! 5. **water** (WATER-RASTER, [`super::mesh_core::water`]): RC-WATER's lit water from its
//!    rastered surfaces at the primary's samples, over the dry picture and the life layer.
//! 6. **resolve**: the final colour into an sRGB image (captures, readback).
//!
//! Between the refine and the resolve, RC-SKY's passes ([`sky`]): the whole sky, the
//! weather and the bloom over the core's outputs, as [`SkyLook`] says.
//!
//! Temporal antialiasing is not on (it ghosts moving animals); `outputs().motion` and the
//! final colour are its hook. VRAM: nothing reads the motion today, so it is drawn only while
//! something asks for it ([`RenderCore::set_motion`]); otherwise its image is one texel and
//! the mesh's motion pass does not run.
#![forbid(unsafe_code)]

pub mod camera;
pub mod hdr;
pub mod temporal;
mod upscale;
/// FSR-PORT: AMD's FSR 3.1 upscaler on the core's device, and its frame inputs.
pub mod fsr;
mod fsr_game;
pub mod image_aa;
pub mod core_modules;
pub mod fine;
pub mod fine_hold;
pub mod vine;
pub mod fine_live;
pub mod fine_sun;
pub mod meadow;
pub mod rock_look;
pub mod life;
mod layer_b;
mod vine_bounds;
pub mod particles;
/// RS-DRAW: the rimling's swarms as dots, drawn by the particle pass on their own budget.
pub mod pod_dots;
pub mod plant_cull;
pub mod plant_why;
pub mod figure_why;
mod plant_replay;
pub use plant_replay::PlantReplay;
pub mod plan;
pub mod plan_marks;
pub(crate) mod plan_pass;
pub mod sensor;
pub mod screen_water;
pub mod sky;
pub mod horizon;
pub mod clouds;
pub mod cloud_cells;
pub mod cloud_layer;
pub mod skycut;

use anyhow::{Context, Result, ensure};

use super::Gpu;
use super::shader::Specialization;
use super::voxel::VoxelRenderer;
use crate::voxel::VoxelParams;
pub use camera::{CoreCamera, CoreView, Mat4, Projection, RayMap};
pub use fine::{FineCpu, FineInstance, FineLive, FinePick, FinePlace, FineScene, FineStats, MorphState, PlantMorph, PlantTiming, MORPH_STATES};
pub use fine_live::{LiveArm, LiveCounts, LivePipelines, LiveStats, LiveTimes};
pub use sky::{HazeRule, SkyLook, SkyMap, full_haze_coverage};

/// How the edge rules are drawn ([`CoreLook::edges`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EdgeRules {
    /// None, and no grain: the plain lit faces.
    Off,
    /// Today's rules on every face and edge alike, wherever the camera is.
    #[default]
    Fixed,
    /// The FREE-CAM study's weighting: a bevel or contour as far as the face beyond its
    /// edge is turned away from the ray (today's picture at today's view).
    Facing,
}

/// The antialiasing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Antialias {
    /// One ray a pixel.
    None,
    /// One ray a pixel, and a 3x3 supersample where a pixel's colour differs from a
    /// neighbour's by more than `threshold` (8-bit sRGB steps over 255, largest channel).
    Adaptive { threshold: f32 },
    /// `samples` x `samples` rays at every pixel (odd; the study's reference).
    Everywhere { samples: u32 },
}

/// The adaptive threshold: 4 sRGB steps, over the grain between two texels of a face and
/// under the edge bands, creases and shadow edges.
pub const DEFAULT_THRESHOLD: f32 = 4.0 / 255.0;

impl Default for Antialias {
    fn default() -> Self {
        Self::Adaptive {
            threshold: DEFAULT_THRESHOLD,
        }
    }
}

/// What finds the surface each pixel sees (MESH-PRIMARY, `design/render-architecture-2026-10-20.md`
/// §1.1). Both shade it with the same functions and write the same outputs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Primary {
    /// One DDA ray a pixel, refined 3x3 where the flag pass lists ([`Antialias`]): the
    /// reference.
    #[default]
    Ray,
    /// The chunk meshes ([`super::mesh_core`]) rastered with `samples` (1, 4 or 8) a pixel,
    /// each distinct face texel shaded once and the pixel their coverage-weighted mean. The
    /// terrain and (MESH-GLYPHS) the volume's stamped cells, each sample of a stamped cell's
    /// face kept where its glyph is opaque, as the ray's walk stops. The water's surfaces are
    /// rastered at the same samples (WATER-RASTER).
    Mesh { samples: u32 },
}

/// The mesh primary at 4x, the architecture's pick (§1.1).
pub const MESH_4X: Primary = Primary::Mesh { samples: 4 };

/// Fully hazed laps become sky, including their MSAA edge samples.
/// Keep the same full-haze distance for every primary and sample count.
fn haze_cull_depth(look: CoreLook, enabled: bool, full: f32) -> f32 {
    if enabled && look.haze { full } else { 0.0 }
}

#[cfg(test)]
mod haze_cull_tests {
    use super::*;
    use crate::wgpu_backend::mesh_core::haze_reach;

    #[test]
    fn msaa_culls_only_fully_hazed_laps() {
        for primary in [Primary::Ray, Primary::Mesh { samples: 1 }, MESH_4X, Primary::Mesh { samples: 8 }] {
            let look = CoreLook { primary, haze: true, ..CoreLook::default() };
            let mut view = CoreCamera::orthographic([0.0; 3], 0.0, 35.0, 32.0).view((160, 90));
            view.eye = [0.0, 100.0, 0.0];
            view.haze_full = haze_cull_depth(look, true, 10.0);
            assert_eq!(view.haze_full, 10.0);
            // Whole lap boxes: any point inside the full-haze radius keeps the lap,
            // regardless of altitude. A fully hazed tangent is culled as before.
            for (x, z, kept) in [(9.5, 0.0, true), (10.0, 0.0, false), (11.0, 0.0, false),
                (7.0, 7.0, true), (8.0, 8.0, false), (-2.0, -2.0, true)] {
                assert_eq!(haze_reach(&view, [x, -20.0, z], [x + 4.0, 200.0, z + 4.0]), kept, "{primary:?} {x},{z}");
            }
            for cutoff in [haze_cull_depth(look, false, 10.0),
                haze_cull_depth(CoreLook { haze: false, ..look }, true, 10.0),
                haze_cull_depth(look, true, 0.0)] {
                view.haze_full = cutoff;
                assert!(haze_reach(&view, [20.0; 3], [30.0; 3]));
            }
        }
    }
}

/// What the core draws and how.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreLook {
    pub plan: plan::PlanLook,
    /// SENSOR: the drone's sensor view where plants hide an animal ([`sensor`]); off (the
    /// default) draws today's picture and allocates nothing. Not drawn in the plan view.
    pub sensor: sensor::SensorLook,
    /// What finds each pixel's surface; `Ray` by default.
    pub primary: Primary,
    pub edges: EdgeRules,
    /// The volume's stamped plant and animal cells, drawn as the study drew them (their
    /// glyph's front rows on every side): the interim for whatever the plant and animal
    /// passes do not draw.
    pub stamped: bool,
    /// The animal and plant passes (RC-LIFE): today's figures, and today's plant pass where
    /// the renderer draws plants as models (whose dry cells the walk then leaves out).
    pub life: bool,
    /// Reuse the shared corners of each plant visibility quad. On by default.
    pub indexed_plant_quads: bool,
    /// Submitted quads and resident packed bytes for free-camera vine detail.
    pub vine_limits: Option<(u32, u32)>,
    /// FAR-COVER-2 trial: beyond a handover size, plant cells drawn as one box a 2x2x2 block
    /// of the world grid ([`life::plant_far`]); `None` (the default) draws every cell.
    pub far_cover: Option<life::plant_far::FarSettings>,
    /// Today's haze by world z.
    pub haze: bool,
    /// HORIZON: where a torus's copies stop and how the land ends there ([`horizon`]);
    /// `Today` (the default) is the torus haze alone, as before. Rings ignore it.
    pub horizon: horizon::Horizon,
    /// CLOUDS: how the clouds are drawn ([`clouds`]); `Sky` (the default) is today's painted
    /// clouds.
    pub clouds: clouds::Clouds,
    /// CLOUDS: the sky's cloud cover and storm held at these (0..1 each) for a capture; `None`
    /// follows the world's weather.
    pub capture_clouds: Option<[f32; 2]>,
    pub aa: Antialias,
    /// Skip empty bricks (off walks every cell: a check that skipping changes nothing).
    pub skip: bool,
    /// Today's lit water (`shaders/rcore_water.wgsl`): the volume's free water, its depth,
    /// surface, mirror and details. Off draws the ground under it dry.
    pub water: bool,
    /// The water's surface terms (light, mirror, rings, foam, glints) at each sample's own
    /// entry point rather than at the centre of the face texel it came in through (today's,
    /// where a pixel is a texel): a study switch, off by default.
    pub water_smooth: bool,
    /// How falling water is drawn: Wrysk's pick, the soft sheet, by default (RC-STREAM).
    pub stream: StreamLook,
    /// WATER-V2: the water drawn from the frame (screen space, [`screen_water`]) with these
    /// numbers, in place of today's traced water; `None` (the default) draws today's unless
    /// `water_weather` supplies the screen-water numbers.
    pub water_screen: Option<screen_water::ScreenWater>,
    /// Free-camera weather mapping; takes precedence over a fixed screen preset.
    pub water_weather: Option<screen_water::WeatherWater>,
    /// The mesh sun. The reference marches, and the app defaults to the filtered map.
    pub sun: SunPath,
    pub shadow_growth_steps: u32,
    pub shadow_index_pages_per_frame: u32,
    pub shadow_tile_texels: u32,
    pub shadow_tiles_per_frame: u32,
    pub shadow_drift_texels: f32,
    /// A frozen-world headless capture can replay the configured day separately.
    pub capture_day: Option<[f32; 3]>,
    /// YEAR-SUN: and the season with it (noon height in radians, the sun's size, its light).
    pub capture_year: Option<[f32; 3]>,
    /// REAL-LIGHT: and the light model with it (`None`: `[light] model`), for the lean and
    /// real pictures side by side.
    pub capture_light: Option<crate::weather::LightModel>,
    pub shadow_ground_mask: u32,
    pub temporal: Option<temporal::Settings>,
    /// FSR-PORT: while `temporal` is set, AMD's FSR upscaler resolves the jittered scene in
    /// place of the game's own resolve (`None`, the default). Ignored without `temporal`.
    pub fsr: Option<temporal::FsrSettings>,
    /// AA-SETTINGS: the render scale without the temporal resolve, output pixels per scene
    /// pixel along either axis (1..=2): above 1 the scene is drawn smaller and a bilinear pass
    /// brings it to the output size before the atmosphere ([`upscale`]). 1 (the default)
    /// draws at the output size with no extra pass. Ignored while `temporal` is set (its own
    /// `render_ratio` decides) and in the plan view.
    pub upscale: f32,
    /// IMAGE-AA: a single-frame edge filter over the displayed picture (off by default).
    pub image_aa: image_aa::ImageAa,
    /// Incremented for explicit cuts, even a small set_focus.
    pub camera_epoch: u64,
    /// A dirty cached plant tile keeps its last depths until it is repainted.
    pub shadow_hold_tiles: bool,
    /// SUNMAP-STALE: a replacement sun projection swaps in once every visible tile has been
    /// painted for it, its later caster edits carried on as the shown map's are. False waits
    /// until it owes nothing, which plants growing in view can postpone for good.
    pub shadow_swap_painted: bool,
    /// How the body-cube raster samples direct sun. Fine models have their own raster.
    pub figure_sun: FigureSun,
    /// FAR-LOOKS: how fine models (ground cover, animals) and body cubes query direct sun when
    /// traced shadows are active (`March`: today's software march; `Hardware`: hardware ray).
    pub fine_sun: FineSun,
    /// GRASS-5: the painted meadow's weather-driven wind strength and light sheen.
    pub meadow: meadow::MeadowLook,
    /// ROCK-LOOK: how bare rock is drawn ([`rock_look::RockDraw`]): Wrysk's cap-grain by
    /// default (ROCK-BLEND); [`rock_look::RockDraw::TODAY`] is the picture before it.
    pub rock: rock_look::RockDraw,
    /// HDR-OUTPUT: display output format and HDR tone step (off by default: SDR RGBA8 unchanged).
    pub hdr: hdr::HdrOutput,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FigureSun {
    /// The reference software walk, independently of the terrain's sun path.
    #[default]
    March,
    /// Share a top-centre sun answer across each posed body cube.
    PerCube,
}

/// FAR-LOOKS: how fine models and animals query direct sun when traced shadows are active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FineSun {
    /// Today's software march per fragment (`rcSun`).
    #[default]
    March,
    /// Trace terrain with the hardware ray query, the way the terrain and plant passes do.
    Hardware,
}

/// RTX-APP (Wrysk, 2026-10-20: "yes enable in app"): how the mesh primary's sun ray (its
/// shade passes' `rcSun`) finds what stops it. The ray primary and animal passes march; the water passes and, unless disabled
/// with `RenderCore::set_plant_hardware_sun`, the plant shade share the mesh hardware sun.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SunPath {
    /// The brick march, on every device: the reference.
    #[default]
    March,
    /// Traced by the RTX cores against the meshes' acceleration structures where the device
    /// has ray queries ([`Gpu::ray_queries`]) and the hardware sun's pipelines have been
    /// handed in ([`RenderCore::set_hardware_sun`], compiled ahead off the frame path); the
    /// march until then and everywhere else.
    Hardware,
    /// RF-SWITCH 4a (render-feed plan §2.4): the terrain traced in hardware, then the march
    /// over the bricks holding sun-stopping parts (`MeshSun::HardwarePlantMarch`): plants
    /// leave the chunk meshes under the render feed, so their shadows come from the volume's
    /// parts, not stop geometry. The traced setting uses the march where
    /// [`Self::Hardware`] would march.
    HardwarePlantMarch,
    /// STEP4-MEASURE, **timing only, never a look**: the terrain traced in hardware alone,
    /// for the mesh passes and the plant shade (`MeshSun::HardwareTerrain`): plants, logs
    /// and interim animals cast no shade. Against [`Self::HardwarePlantMarch`] it prices the
    /// march over the sun-stopping bricks. Its passes compile on the first frame that asks.
    HardwareTerrain,
    /// Plant depths retained across frames, with dynamic terrain and animal casters.
    Cached { include_ground: bool, filtered: bool },
    Raster { terrain_ray: bool, coarse: bool, small: bool, draw_only: bool },
}

impl SunPath {
    pub const FILTERED_MAP: Self = Self::Cached { include_ground: false, filtered: true };

    /// Whether the sun is traced in hardware where the device can.
    pub fn hardware(self) -> bool {
        matches!(self, Self::Hardware | Self::HardwarePlantMarch | Self::HardwareTerrain | Self::Raster { terrain_ray: true, .. })
    }

    /// The mesh path's shade passes this sun draws with.
    #[cfg(feature = "rtx")]
    fn mesh_sun(self) -> super::mesh_core::rtx::MeshSun {
        use super::mesh_core::rtx::MeshSun;
        match self {
            Self::March => MeshSun::March,
            Self::Hardware => MeshSun::Hardware,
            Self::HardwarePlantMarch => MeshSun::HardwarePlantMarch,
            Self::HardwareTerrain | Self::Raster { terrain_ray: true, .. } => MeshSun::HardwareTerrain,
            Self::Raster { .. } | Self::Cached { .. } => MeshSun::March,
        }
    }
}

/// RC-STREAM (2026-10-20): softer falling-water candidates, each keeping today's water
/// colours and streak motion (`shaders/rcore_water.wgsl`, `rcStream*`). Wrysk picked C, the
/// soft sheet, as the default ("i guess C is okay. i dont love it though. might wanna keep the
/// RC-WATER still and put it under a toggle or revisit later"): RC-WATER's flat rule is the
/// toggle, and B stays reachable for a later look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StreamLook {
    /// RC-WATER's carry-over of today's flat rule: each falling cell a box with its own
    /// opacity, a bright top and skin line, terms by face texel.
    Flat,
    /// A: no box edges. Per cell still, but a run of falling cells along the ray takes one
    /// cell's opacity (shared faces suppressed); no skin line or bright top; terms per sample.
    NoEdges,
    /// B: the falling water as a smooth field (trilinear over the cells' fills, iso 0.5):
    /// rounded ribbon, opacity by path length, light and Fresnel mirror from its normal.
    Smooth,
    /// C: a soft translucent sheet: opacity and tint from the thickness through falling
    /// water (lighter where thin), streaks only, no face terms. The default.
    #[default]
    Sheet,
}

impl StreamLook {
    fn code(self) -> u32 {
        match self {
            Self::Flat => 0,
            Self::NoEdges => 1,
            Self::Smooth => 2,
            Self::Sheet => 3,
        }
    }
}

impl CoreLook {
    /// The water passes selected by this frame, including weather-driven screen water.
    pub fn water_passes(&self) -> super::mesh_core::water::WaterPasses {
        use super::mesh_core::water::WaterPasses;
        if self.water_weather.is_some() || self.water_screen.is_some() {
            WaterPasses::Screen
        } else {
            WaterPasses::Today
        }
    }

    /// AA-SETTINGS: one sample a pixel (the temporal resolve's jittered one, or the one-sample
    /// mesh without it: the Settings page's Off). The plants are then drawn at one sample too.
    pub fn one_sample(&self) -> bool {
        self.temporal.is_some() || self.primary == (Primary::Mesh { samples: 1 })
    }

    /// Full-size four-sample free camera with the filtered cached sun.
    pub fn four_samples() -> Self {
        Self {
            primary: MESH_4X,
            sun: SunPath::FILTERED_MAP,
            ..Self::default()
        }
    }

    /// **The hardware sun's pipelines a frame of this look draws with** (WARM-KEY): its sun at
    /// its mesh's sample count; `None` where none is traced (the ray primary, or the march).
    /// What the app warms ahead ([`super::mesh_core::rtx::RtxPipelines::build_for`]).
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_mode(&self) -> Option<super::mesh_core::rtx::RtxMode> {
        match self.primary {
            Primary::Mesh { samples } if self.sun.hardware() => {
                Some(super::mesh_core::rtx::RtxMode { sun: self.sun.mesh_sun(), multisampled: samples > 1 })
            }
            _ => None,
        }
    }
}

impl CoreLook {
    /// The default look is also available to the headless examples' constant presets.
    pub const fn defaults() -> Self {
        Self {
            plan: plan::PlanLook::NORMAL,
            sensor: sensor::SensorLook::OFF,
            primary: Primary::Ray,
            edges: EdgeRules::Fixed,
            stamped: true,
            life: true,
            indexed_plant_quads: true,
            vine_limits: None,
            far_cover: None,
            haze: true,
            horizon: horizon::Horizon::TODAY,
            clouds: clouds::Clouds::SKY,
            capture_clouds: None,
            aa: Antialias::Adaptive { threshold: DEFAULT_THRESHOLD },
            skip: true,
            water: true,
            water_smooth: false,
            stream: StreamLook::Sheet,
            water_screen: None,
            water_weather: None,
            sun: SunPath::March,
            shadow_growth_steps: 4,
            shadow_index_pages_per_frame: 512,
            shadow_tile_texels: 128,
            shadow_tiles_per_frame: 8,
            shadow_drift_texels: 4.,
            capture_day: None,
            capture_year: None,
            capture_light: None,
            shadow_ground_mask: 20,
            temporal: None,
            fsr: None,
            upscale: 1.0,
            image_aa: image_aa::ImageAa::Off,
            camera_epoch: 0,
            shadow_hold_tiles: true,
            shadow_swap_painted: false,
            figure_sun: FigureSun::March,
            fine_sun: FineSun::March,
            meadow: meadow::MeadowLook::DEFAULT,
            rock: rock_look::RockDraw::DEFAULT,
            hdr: hdr::HdrOutput::OFF,
        }
    }
}

impl Default for CoreLook {
    fn default() -> Self { Self::defaults() }
}

/// A box of dirty cells, every level: x round the ring (`x.end` may pass the width and
/// wraps), z across the strip (clipped to the depth; on a torus, WRAP-RENDER, `z.end` may pass
/// the depth and wraps as x does).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileBox {
    pub x: std::ops::Range<u32>,
    pub z: std::ops::Range<u32>,
}

/// What the cells under a brick patch changed in, for what follows the terrain alone (the
/// slicer's sky fan, [`skycut`]): DIG-PATH (Astra's review R2).
#[derive(Clone, Copy, Debug)]
pub enum TerrainChange<'a> {
    /// Not known: the terrain may have moved anywhere under the patch (everything is recast).
    Unknown,
    /// Only water or life moved: nothing that follows the terrain is recast.
    None,
    /// The terrain moved in these boxes alone.
    Cells(&'a [skycut::CellBox]),
}

/// RB-UNTANGLE: what a brick patch owes the mesh primary ([`RenderCore::record_tiles_typed`]).
#[derive(Clone, Copy, Debug)]
pub enum MeshMark<'a> {
    /// The meshes under every patched tile (a whole rebuild: every mesh), as before typing.
    Under,
    /// The meshes under these tiles alone: where a cell's class (terrain, or a stamped part)
    /// changed.
    Tiles(&'a [TileBox]),
    /// Every mesh (the classes may have changed anywhere).
    All,
    /// None: the classes did not change, or their meshes come prepared
    /// ([`RenderCore::install_meshes`]).
    Nothing,
}

/// RB-UNTANGLE-3: one frame's mesh work for [`RenderCore::install_meshes`].
#[derive(Default)]
pub struct MeshWork {
    /// A whole world's classes and meshes: staged, shown when all are written.
    pub whole: Option<super::mesh_core::WholeMeshes>,
    /// One group of chunk meshes too big for a frame: staged likewise.
    pub staged: Option<Vec<([u32; 3], super::mesh_core::mesher::ChunkMesh)>>,
    /// Cell boxes (origin, extent) whose classes to bring up.
    pub boxes: Vec<([u32; 3], [u32; 3])>,
    /// Groups of chunk meshes to show this frame, each whole.
    pub now: Vec<Vec<([u32; 3], super::mesh_core::mesher::ChunkMesh)>>,
    /// Quads this frame writes at most (a staged install takes what the groups leave).
    pub budget: u64,
}

/// RB-UNTANGLE-3: what [`RenderCore::install_meshes`] did.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshInstalled {
    /// The chunks shown this frame (groups written, a staged install finished).
    pub shown: super::mesh_core::Remesh,
    /// Quads a staged install wrote this frame, not shown yet.
    pub staged_quads: u64,
    /// A staged install is still going in.
    pub staging: bool,
    /// The pool had no room for a group even grown: it was not written; whole meshes owed.
    pub no_room: bool,
}

/// VIEW-DISTANCE: what the last recorded frame iterated over map copies, counted
/// ([`RenderCore::view_counts`]): the sun raster's lap pairs (one terrain, plant and figure
/// draw round each) and the terrain quads it drew, and the particle evaluation's counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewCounts {
    pub sun_laps: u32,
    pub sun_terrain_quads: u64,
    pub particles: particles::Counts,
}

/// Reprojection events for one recorded frame. Edits to the current projection are separate work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShadowRebuild {
    pub started: bool,
    /// A replacement projection was being built, including its first and swapping frames.
    pub in_progress: bool,
    pub swapped: bool,
}

/// GPU time of each pass, ms, and how many pixels the refine pass traced.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoreTimes {
    /// Terrain, plants, figures (including fine models), depth copy. Within raster.
    pub sun_map_ms: [f64; 4],
    /// The primary pass: the ray core's, or the mesh's raster, shade, extra and motion.
    pub primary: f64,
    /// On [`Primary::Mesh`]: the raster and the main-texel shade inside `primary` (the rest
    /// is the extra texels and the motion); 0 on `Ray`.
    pub raster: f64,
    pub shade: f64,
    /// WATER-RASTER: the whole water layer (build, raster and shades), its build
    /// and raster alone, and its pass over the pixels the every-pixel shade lists (and how
    /// many). FREE-WATER: of `water_raster`, the build alone (0 on a frame that built nothing).
    pub water: f64,
    pub water_raster: f64,
    pub water_build: f64,
    /// W-TILES: the tiles (16 x 8 pixels) the water's shade took (read back with
    /// `water_listed`; 0 where that is not).
    pub water_tiles: u32,
    pub water_extra: f64,
    pub water_listed: u32,
    pub flag: f64,
    pub refine: f64,
    /// The plant pass (RC-LIFE): visibility and shade; FAR-512: its visibility alone.
    pub plants: f64,
    pub plant_vis: f64,
    /// RF-PLANT-COST: of `plants`, the GPU cull (inside `plant_vis`), the shade's plan and
    /// arguments, its job pass (each texel lit: the sun, AO and sky) and the full-screen
    /// shade (0 where a part did not run).
    pub plant_cull: f64,
    pub plant_plan: f64,
    pub plant_jobs: f64,
    pub plant_shade: f64,
    /// FAR-512: on [`Primary::Mesh`], the extra pass alone (`primary - raster - shade` is it
    /// and the motion pass).
    pub extra: f64,
    /// FAR-512: of `extra`, the split's plan and its job pass (0 with the split off).
    pub extra_plan: f64,
    pub extra_jobs: f64,
    /// The animals (RC-LIFE): their layers and the composite.
    pub figures: f64,
    /// Time within the figure pass spent building the per-cube sun answers.
    pub figure_cube_sun: f64,
    /// RC-SKY: the sky and weather pass, and the bloom.
    pub atmos: f64,
    pub bloom: f64,
    /// PARTICLE-CORE: the particle pass's GPU time, its base slots (admitted emitters' counts)
    /// and submitted instances (lap copies in view), and the CPU's preparation (evaluation, laps,
    /// culling, sort) and upload, ms.
    pub particles: f64,
    pub particle_base: u32,
    pub particle_submitted: u32,
    pub particle_prep: f64,
    pub particle_upload: f64,
    /// The display resolve, and TAA-2's temporal resolve when it runs.
    pub resolve: f64,
    pub refined: u32,
    /// GPU-PROF: every pass in the order the GPU ran them, ms between consecutive stamps
    /// ([`STAMP_LAPS`]): a whole partition of the frame's recorded work, from the first
    /// command the core encodes to the end of the display resolve.
    pub laps: [f64; STAMP_LAPS.len()],
    /// GPU-PROF: the GPU clock (ms) at the frame's first and last stamp, so consecutive
    /// frames (and the GPU world's frames, on the same clock) show the gaps between them.
    pub span_ms: [f64; 2],
}

/// FINISH-ASIDE: the stamps a picture recorded in parts is cut at ([`RenderCore::begin_cut`]),
/// three parts of the mesh primary's frame: the sun maps (stamp 26, before the mesh raster);
/// the mesh raster and shade, the plants and figures (stamp 5, before the water); the water
/// and everything after it, finished by the picture thread. Both are pass boundaries (a
/// stamp takes the encoder) and lie before the water raster, whose depth is stored
/// `Discard`: wgpu clears a discarded surface read later only within one command buffer, so
/// no cut may fall between that pass and the end.
pub const CUT_AT: [u32; 2] = [26, 5];

/// FINISH-ASIDE: a picture being recorded in parts.
struct Cut {
    aside: super::finish_aside::FinishAside,
    label: &'static str,
    parts: std::sync::Mutex<Vec<super::finish_aside::Finishing>>,
}

/// GPU-PROF: [`RenderCore::record`]'s stamps in the order the GPU reaches them.
pub const STAMP_ORDER: [usize; STAMPS as usize] =
    [29, 0, 23, 24, 25, 26, 11, 12, 16, 17, 15, 1, 2, 3, 30, 20, 14, 21, 22, 4, 27, 5, 19, 6, 13, 7, 31, 32, 28, 8, 18, 9, 10];

/// GPU-PROF: the passes between consecutive [`STAMP_ORDER`] stamps ([`CoreTimes::laps`]).
/// `pre`: what the core encodes before its passes (the sky cut's share); `mesh_raster` takes
/// the vine patches and the terrain raster; `extra_rest` the extra pass after its jobs;
/// `motion` the mesh's motion pass; `plant_vis` the visibility pass after its cull.
/// SENSOR-TRIM: `sensor_arm` the drone sensor view's arm and snapshot (before the life passes),
/// `sensor_field` its boxes, mask and distance, `sensor_composite` its composite (after the
/// water); all three empty while it is off.
pub const STAMP_LAPS: [&str; STAMPS as usize - 1] = [
    "pre", "sun_terrain", "sun_plants", "sun_figures", "sun_depth_copy", "mesh_raster", "mesh_shade",
    "extra_plan", "extra_jobs", "extra_rest", "motion", "flag", "refine", "sensor_arm", "plant_cull", "plant_vis",
    "plant_plan", "plant_jobs", "plant_shade", "figure_cube_sun", "figures", "water_build",
    "water_raster", "water_shade", "water_extra", "sensor_field", "sensor_composite", "temporal", "atmos", "particles",
    "bloom", "resolve",
];

impl CoreTimes {
    /// Scene geometry and shading, including the sun map, water and life.
    pub fn core(&self) -> f64 {
        self.primary + self.water + self.flag + self.refine + self.plants + self.figures
    }

    /// All timed work from the first core command through the display resolve.
    /// The separately submitted world feed has its own timestamps. Use the pass
    /// totals so captures aggregating individual passes can also call this.
    pub fn frame(&self) -> f64 {
        self.laps[0] + self.core() + self.atmos + self.particles + self.bloom + self.resolve
    }

    /// The passes' times from [`RenderCore::record`]'s [`STAMPS`] timestamps `t` (ticks of
    /// `period` ms): the one mapping both read-back paths use (the waited frame and APP-FRAME's
    /// retired one), so a stamp moved in `record` moves for both.
    fn from_stamps(t: &[u64], period: f64, mesh: bool, refined: u32, water_listed: u32, parts: particles::ParticleStats) -> Self {
        let ms = |a: usize, b: usize| t[b].wrapping_sub(t[a]) as f64 * period;
        Self {
            sun_map_ms: [ms(0, 23), ms(23, 24), ms(24, 25), ms(25, 26)],
            primary: ms(0, 1),
            raster: if mesh { ms(0, 11) } else { 0.0 },
            shade: if mesh { ms(11, 12) } else { 0.0 },
            flag: ms(1, 2),
            refine: ms(2, 3),
            plants: ms(3, 4),
            plant_vis: ms(3, 14),
            plant_cull: ms(3, 20),
            plant_plan: ms(14, 21),
            plant_jobs: ms(21, 22),
            plant_shade: ms(22, 4),
            extra: if mesh { ms(12, 15) } else { 0.0 },
            extra_plan: if mesh { ms(12, 16) } else { 0.0 },
            extra_jobs: if mesh { ms(16, 17) } else { 0.0 },
            figures: ms(4, 5),
            figure_cube_sun: ms(4, 27),
            water: ms(5, 7),
            water_raster: ms(5, 6),
            water_build: ms(5, 19),
            water_tiles: 0,
            water_extra: ms(13, 7),
            water_listed,
            atmos: ms(28, 8),
            particles: ms(8, 18),
            bloom: ms(18, 9),
            particle_base: parts.counts.base,
            particle_submitted: parts.counts.submitted,
            particle_prep: parts.prep_ms,
            particle_upload: parts.upload_ms,
            // TAA-2: the temporal resolve (stamps 7 to 28; nothing without it) and the display.
            resolve: ms(9, 10) + ms(7, 28),
            refined,
            laps: std::array::from_fn(|i| ms(STAMP_ORDER[i], STAMP_ORDER[i + 1])),
            span_ms: [t[29] as f64 * period, t[10] as f64 * period],
        }
    }
}

/// FAR-512: one frame's work, counted ([`RenderCore::set_counting`]): the mesh primary's
/// shade and extra passes (`mesh_shade.wgsl` `MS_N_*`), the plant passes (`rcore_plant.wgsl`
/// `PL_N_*`) and the laps and instances drawn. Sun queries are the hardware's where
/// `hardware_sun` (the mesh passes); plant queries use hardware too unless disabled with
/// `RenderCore::set_plant_hardware_sun`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorkCounts {
    /// TAA-2's resolve: pixels, history fact taps, figure/plant coverage reads, neighbour colour
    /// reads (live water), history colour taps, and pixels started cold although history
    /// existed (`render_core/temporal.wgsl`).
    pub temporal_reads: [u32; 6],
    /// IMAGE-AA's filter (`render_core/image_aa/*.wgsl`), by lane. FXAA: pixels, texture
    /// reads, pixels past the early exit. SMAA: edge pixels run, edge-pass reads, pixels with
    /// an edge (the stencil), weight pixels run, weight-pass reads, blend pixels, blend-pass
    /// reads, pixels that blended.
    pub image_aa_reads: [u32; 8],
    /// The scene draws recorded for the last frame (the temporal resolve draws it once).
    pub scene_draws: u32,
    /// Shade: pixels whose main texel was shaded (of them stamped cells'), pixels listed for
    /// the extra pass, sun queries.
    pub main: u32,
    pub main_stamped: u32,
    pub listed: u32,
    pub shade_suns: u32,
    /// Extra: the listed pixels' other texels (of them stamped cells'); taken from a
    /// neighbour; pixels under the cap; past the cap taken from a texel of its class, or with
    /// none shaded (`fallback`); shaded in full (within the cap and fallbacks); the cap's own
    /// sun queries; of the probes that cast a ray and whose texel was then shaded in full, those
    /// whose full shade did not take that ray (`probes_lost`: cast again, before FIX-R4 or under
    /// [`RenderCore::set_recast_probes`]) and those it took instead of casting
    /// (`probes_reused`); the sun rays cast inside the full shades (`extra_suns`).
    pub other: u32,
    pub other_stamped: u32,
    pub reused: u32,
    pub capped_px: u32,
    pub borrowed: u32,
    pub fallback: u32,
    pub shaded: u32,
    pub probes: u32,
    pub probes_lost: u32,
    pub probes_reused: u32,
    /// Of the full shades, those the split extra pass's job pass made.
    pub jobs: u32,
    pub extra_suns: u32,
    /// Terrain visibility reads to group samples by key, then to recover first samples
    /// from saved groups in the extra passes. The job pass separately reads one per job.
    pub group_reads: u32,
    pub representative_reads: u32,
    /// Distinct non-sky texels in the pixels sent to the terrain extra passes.
    pub listed_texels: u32,
    /// Multi-texel pixels resolved before reserving an extra-list entry.
    pub one_light_pixels: u32,
    /// ONE-LIGHT-3: pixels in the blend to one light (`[light] one_light_full_px` to 1 px)
    /// listed for the extra pass with a shared light beside their exact texels (`shadeOne`).
    pub one_light_blend: u32,
    /// ONE-LIGHT-4: pixels under one light whose shadow-edge exchange changed them (`shadeMix`).
    pub one_light_mixed: u32,
    /// Mesh main pass: vine pixels and figure-depth walks. The detailed study also counts
    /// walk steps, brick/voxel texture loads, packed map height reads and sun march steps.
    pub vine_pixels: u32,
    /// Pixels whose dominant visibility sample belongs to packed vine geometry.
    pub fine_vine_pixels: u32,
    pub vine_walks: u32,
    /// Indirect list length and nonempty blocker dispatches in the detailed study.
    pub vine_compacted_pixels: u32,
    pub vine_dispatches: u32,
    pub vine_steps: u32,
    pub vine_walk_reads: u32,
    pub terrain_map_reads: u32,
    pub terrain_sun_steps: u32,
    /// Deferred figure-fragment vine queries, steps and brick/voxel reads (detailed study).
    pub figure_vine_walks: u32,
    pub figure_vine_steps: u32,
    pub figure_vine_reads: u32,
    /// Raster fragments requesting a vine tile in the detailed read study.
    pub figure_vine_requests: u32,
    /// Plants: the cell visibility pass's fragments run and written. The shade counts both
    /// cells and grown models: pixels with a layer sample, the samples, those behind the core's
    /// surface, the distinct texels shaded, their sun queries, and the pixels a plant covers.
    pub plant_frags: u32,
    /// Springturf, velvetpad, other, each split at projected cell edges of 1, 2 and 4 pixels.
    pub plant_census_cells: [u32; 12],
    pub plant_census_fragments: [u32; 12],
    pub plant_certified_fragments: u32,
    /// Cell and far-block visibility vertex invocations, clipper inputs and outputs, fragment invocations.
    pub plant_statistics: Option<[u64; 4]>,
    /// Candidates whose rest-coordinate neighbour across the face contains a plant.
    pub plant_neighbour_frags: u32,
    /// Fragments certified opaque by the uploaded glyph tile and current material.
    pub plant_hole_free_frags: u32,
    /// Candidates beyond the core surface and its plant depth bias (before glyph/depth rejection).
    pub plant_terrain_frags: u32,
    /// Successful hardware depth writes, summed up to 2048 per sample.
    pub plant_depth_writes: u32,
    /// Samples at the 2048-write bound. Zero means the sum is exact.
    pub plant_write_limit_samples: u32,
    pub plant_written: u32,
    pub plant_pixels: u32,
    pub plant_samples: u32,
    pub plant_hidden: u32,
    pub plant_texels: u32,
    pub plant_suns: u32,
    pub plant_shown: u32,
    /// FAR-COVER-2: the far blocks listed (all laps), whether their list ran out of room,
    /// listed blocks by the render pixels one voxel spans at their centre (under 1, 1 to 2,
    /// 2 to 4, 4 and over), the voxels they stand for; the far draw's fragments run, written
    /// and written by filling (no voxel under them).
    pub far_blocks: u32,
    pub far_overflow: u32,
    pub far_blocks_by_px: [u32; 4],
    pub far_voxels: u32,
    pub far_frags: u32,
    pub far_written: u32,
    pub far_filled: u32,
    /// PLANT-WHY: the instances each lap's draw asked for (the first 16 laps), the light jobs
    /// the plan listed (before the room's cap), the job pass's sun queries (of `plant_suns`;
    /// the rest are the shade's own), and the texels the shade lit itself (no room for jobs).
    pub plant_instances_by_lap: [u32; 16],
    pub plant_jobs_listed: u32,
    pub plant_job_suns: u32,
    pub plant_self_lit: u32,
    /// PLANT-WHY: the cell and far-block pipeline statistics, excluding grown models
    /// (`None` where the device has no statistics queries or the plants are not fed).
    pub plant_stats: Option<plant_why::PlantStats>,
    /// Body-cube fragment invocations in the counted raster, and their direct sun lookups.
    /// A shaded rim can ask alongside the face. Fine models use a separate raster.
    pub figure_frags: u32,
    pub figure_suns: u32,
    /// Top-centre sun lookups in the per-cube compute pass.
    pub figure_cube_suns: u32,
    /// FIGURE-WHY: the animal layers' pipeline statistics as the timed frames draw them, the
    /// body cubes' and the fine models' (`None` where the device has no statistics queries or
    /// no animal was drawn), and the fine pass's draws (`None` without fine models).
    pub figure_stats: Option<figure_why::FigureStats>,
    pub fine: Option<FineStats>,
    /// TRI-WHY: the fine entries by kind, level and size, and those hidden (`None` without
    /// fine models).
    pub fine_census: Option<fine::census::FineCensus>,
    /// The mesh raster's laps, the terrain's and the stamped cells'.
    pub mesh_laps: u32,
    pub glyph_laps: u32,
    pub life: life::LifeDraws,
    pub hardware_sun: bool,
    /// WATER-FAR: the water layer's shade and extra passes and its draws.
    pub water: super::mesh_core::water::WaterCounts,
}

/// The timestamps [`RenderCore::record`] writes.
pub const STAMPS: u32 = 33;

/// The core's outputs for the passes that attach next (`shaders/rcore.wgsl` documents each
/// texel). All are the picture's size, one texel a pixel, from the centre ray, but
/// `colour`, which is the antialiased final colour.
pub struct CoreOutputs<'a> {
    /// rgba16float, linear light: the antialiased picture.
    pub colour: &'a wgpu::TextureView,
    /// Centre ray with the water most samples met (linear rgba16float).
    /// When water is on, available only after [`RenderCore::set_water_centre`].
    /// Without water this is the dry centre, already drawn by the primary.
    pub centre: Option<&'a wgpu::TextureView>,
    /// rgba16float, linear light: the centre ray's colour before the water (RC-WATER), for a
    /// pass that draws something under it.
    pub dry: &'a wgpu::TextureView,
    /// r32float: view depth to the nearest water the pixel's samples met (today's walk's
    /// depth there; one sample: the centre ray's), voxels; 1e30 for none. `None` from a
    /// producer that draws no water, or with the water off.
    pub water: Option<&'a wgpu::TextureView>,
    /// rg32float: view depth along the camera's axis in red, voxels (1e30: sky).
    /// Green is zero for regular depth, a figure-only depth through a vine, or -1e30
    /// for a one-sample vine whose figure-only depth is resolved at the figure fragment.
    pub depth: &'a wgpu::TextureView,
    /// rgba32uint: the cell; its face, texel, kind, material and edge bands; the depth's bits;
    /// the light its emitter texel sends the bloom (sRGB, pack4x8unorm; through the water in
    /// front of it) and the wet flag (the high byte).
    pub surface: &'a wgpu::TextureView,
    /// rg32float: where the surface was last frame minus where it is, pixels; `None` unless
    /// asked for ([`RenderCore::set_motion`]).
    pub motion: Option<&'a wgpu::TextureView>,
    /// rgba16float, linear: the picture after the sky passes (sky, weather, bloom), when on.
    pub shown: Option<&'a wgpu::TextureView>,
}

/// What brings the scene, drawn at its own size, to the picture's size before the atmosphere:
/// the temporal resolve (TAA-2, Smooth; the game's own or FSR, FSR-PORT) or the plain bilinear
/// upscale (AA-SETTINGS, the render scale under Off and Four samples).
enum Bring<'a> {
    Temporal(&'a mut temporal::Resolve),
    Upscale(&'a mut upscale::Upscale),
}

impl Bring<'_> {
    /// The picture's size.
    fn size(&self) -> (u32, u32) {
        match self { Self::Temporal(t) => t.size, Self::Upscale(u) => u.size }
    }

    /// This frame's sample offset, scene pixels (none for the upscale).
    fn jitter(&self) -> [f32; 2] {
        match self { Self::Temporal(t) => t.jitter, Self::Upscale(_) => [0.; 2] }
    }

    fn coverage(&self) -> Option<&wgpu::TextureView> {
        match self { Self::Temporal(t) => Some(&t.coverage.view), Self::Upscale(_) => None }
    }

    /// The picture-sized colour the atmosphere reads.
    fn resolved(&self) -> &Image {
        match self { Self::Temporal(t) => t.resolved(), Self::Upscale(u) => u.resolved() }
    }

    fn display(&self) -> &wgpu::BindGroup {
        match self { Self::Temporal(t) => t.display(), Self::Upscale(u) => u.display() }
    }

    /// GLOW-EDGE: the picture-sized glow the temporal resolve made for the bloom (none for the
    /// upscale, whose frames are not jittered).
    fn glow(&self) -> Option<&Image> {
        match self { Self::Temporal(t) => Some(t.glow()), Self::Upscale(_) => None }
    }
}

struct Image {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct Targets {
    /// Offset of the sample in these surface words, retained across history resets.
    surface_jitter: [f32; 2],
    output_size: (u32, u32),
    size: (u32, u32),
    /// Which allocation these are (ASTRA D2): every pass that binds them keys its own
    /// groups on it, so a pass idle while they were replaced (one or more times) rebinds.
    generation: u64,
    colour: Image,
    /// The water layer's: the centre colour with its water, the water's view depth, the
    /// surface and final colour it writes (selected by downstream passes), and the life layer
    /// it composes (the life passes draw there with the water on).
    wet: Image,
    water_centre: bool,
    water: Image,
    wet_surface: Image,
    final_wet: Image,
    life: Image,
    final_: Image,
    depth: Image,
    surface: Image,
    /// VRAM: the picture's size while [`RenderCore::set_motion`] asks for it, else one texel
    /// (the ray primary's group still binds an image; its writes past it are skipped).
    motion: Image,
    motion_on: bool,
    /// HDR-OUTPUT: `true` when `srgb` holds `Rgba16Float` linear HDR instead of `Rgba8UnormSrgb`.
    hdr_on: bool,
    srgb: Image,
    /// IMAGE-AA: `srgb` through a non-sRGB view (the encoded values); `None` when `hdr_on`.
    srgb_encoded: Option<wgpu::TextureView>,
    ray: Option<RayTargets>,
    primary_group: wgpu::BindGroup,
    resolve_group: [wgpu::BindGroup; 2],
}

impl Targets {
    fn final_colour(&self, water: bool) -> &Image {
        if water { &self.final_wet } else { &self.final_ }
    }

    fn final_surface(&self, water: bool) -> &Image {
        if water { &self.wet_surface } else { &self.surface }
    }
}

/// The adaptive ray primary's work list and its bindings; absent for the mesh primary.
struct RayTargets {
    list: wgpu::Buffer,
    refine_group: wgpu::BindGroup,
    flag_group: wgpu::BindGroup,
}

struct Bricks {
    l1: Image,
    l2: Image,
    dims1: (u32, u32, u32),
    /// RB-UNTANGLE-4: kept to bind a replacement renderer's volume ([`RenderCore::rebind`]).
    build1_layout: wgpu::BindGroupLayout,
    build1: wgpu::BindGroup,
    build2: wgpu::BindGroup,
}

/// PICK-GROUND: the one-thread pick ([`RenderCore::record_pick`]): its pipeline, the texel it
/// answers, and a ring of where each pick asks (one uniform each, by dynamic offset: picks
/// recorded into one submission each keep their own).
struct Pick {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    at: wgpu::Buffer,
    next: std::sync::atomic::AtomicU32,
    out: Image,
    /// The groups reading each surface output (dry, with water), for the targets' generation.
    groups: std::sync::Mutex<Option<(u64, [wgpu::BindGroup; 2])>>,
}

impl Pick {
    /// Slots in the ring: more than one submission's picks (the middle's and the cursor's).
    const SLOTS: u32 = 16;
    const STRIDE: u64 = 256;

    fn new(gpu: &Gpu, pipeline: wgpu::ComputePipeline, layout: wgpu::BindGroupLayout) -> Self {
        let at = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core pick at"),
            size: Self::STRIDE * u64::from(Self::SLOTS),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let out = image(gpu, "core pick", (1, 1, 1), wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba32Uint, usage);
        Self { pipeline, layout, at, next: Default::default(), out, groups: Default::default() }
    }
}

pub struct RenderCore {
    plan_marks: plan_marks::PlanMarkLayer,
    plan_pass: Option<plan_pass::PlanPass>,
    /// SENSOR: the sensor view's pass, made the first frame it is on; its targets only while on.
    sensor_pass: Option<sensor::SensorPass>,
    drew_plan: bool,
    world_size: (u32, u32, u32),
    /// WRAP-RENDER: the world wraps in z too (a torus; [`Self::wrap_z`]).
    wrap_z: bool,
    primary: wgpu::ComputePipeline,
    refine: wgpu::ComputePipeline,
    pick: Pick,
    flag: wgpu::ComputePipeline,
    resolve: wgpu::RenderPipeline,
    resolve_hdr: wgpu::RenderPipeline,
    level1: wgpu::ComputePipeline,
    level2: wgpu::ComputePipeline,
    primary_layout: wgpu::BindGroupLayout,
    refine_layout: wgpu::BindGroupLayout,
    flag_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    /// REAL-LIGHT + HDR-OUTPUT: the resolve's tone and HDR uniform block (`rcore_post.wgsl`'s
    /// `resolveTone`, group 1: `tone` + `hdr`, 32 bytes).
    tone_buffer: wgpu::Buffer,
    tone_group: wgpu::BindGroup,
    cam_buffer: wgpu::Buffer,
    post_buffer: wgpu::Buffer,
    region_buffer: wgpu::Buffer,
    region_group: wgpu::BindGroup,
    cam_group: wgpu::BindGroup,
    /// RF-VRAM: `cam_group`'s layout, to make it again when the sky cut's cells are made, and
    /// the cells' generation it holds ([`skycut::SkyCut::cells`]).
    cam_layout: wgpu::BindGroupLayout,
    sky_cut_gen: u64,
    bricks: Bricks,
    life: life::Life,
    fine_pipes: fine::FinePipelines,
    /// FINE-VOXEL trial: the fine models' pass, when a scene is set ([`RenderCore::set_fine`]).
    fine: Option<fine::FinePass>,
    /// FINE-MOVE: the presenter's helpers the fine pass walks its cover on ([`Self::set_helpers`]).
    fine_helpers: Option<std::sync::Arc<rayon::ThreadPool>>,
    targets: Option<Targets>,
    /// The last [`Targets::generation`] handed out; it only grows.
    target_generation: u64,
    head_read: wgpu::Buffer,
    timing: super::timing::Timing,
    /// VINE-PREP: the last record's CPU clock at each of its [`STAMPS`] stamps, microseconds
    /// from its start (0: not reached), whether or not the GPU stamps.
    record_cpu_us: [u32; STAMPS as usize],
    /// FINISH-ASIDE: while a picture is recorded in parts ([`Self::begin_cut`]), the helpers
    /// and the parts handed to them.
    cut: Option<std::sync::Arc<Cut>>,
    /// PRES-PROF: the last record's CPU microseconds planning the animal layers
    /// ([`life::Life::plan_figures`]: their screen rects, fine models' spheres included).
    figure_plan_us: u32,
    brick_timing: super::timing::Timing,
    prev_view_proj: Option<Mat4>,
    /// HORIZON: last frame's bend, in this frame's coordinates (the motion's).
    prev_bend: Option<horizon::Bend>,
    temporal_pipes: temporal::Pipelines,
    fit_plant_cap: Option<u32>,
    temporal: Option<temporal::Resolve>,
    /// FSR-ON: why FSR cannot run on this device, once a resolve for it could not be made
    /// ([`Self::fsr_refused`]): Smooth is then drawn by the game's own resolve.
    fsr_refused: Option<String>,
    /// AA-SETTINGS: the bilinear upscale's pipeline and its picture-sized colour, while a
    /// frame without the temporal resolve draws scaled.
    upscale_pipes: upscale::Pipelines,
    upscale: Option<upscale::Upscale>,
    /// IMAGE-AA: the filter's targets at the output size, while one is on.
    image_aa_pipes: image_aa::Pipelines,
    image_aa: Option<image_aa::Filter>,
    /// TAA-2: the centred camera block, copied over `cam_buffer` after the temporal resolve
    /// so the atmosphere, particles and bloom draw from the centred camera.
    cam_centred: wgpu::Buffer,
    /// TAA-2: the frame clock and fine clock the last temporal frame drew at (the life clock),
    /// and its figures' version (RESOLVE-DEFAULT); WIND-PAUSE: and the meadow's wind clock.
    life_clock: Option<(crate::voxel::FrameClock, f64, u64, f64)>,
    fine_clock: f64,
    /// WIND-PAUSE: the meadow wind's clock (seconds), apart from the fine pass's: the app
    /// holds it while the world is paused ([`Self::set_meadow_clock`]).
    meadow_clock: f64,
    /// RESOLVE-LEVELS: pick fine levels by the render target's pixels, as before the fix
    /// (`CUBARIUM_LEVELS_BY=render`; the bench's `app_default_render_levels` arm). Off: by the
    /// output picture's.
    levels_by_render_px: bool,
    scene_draws: u32,
    /// VRAM: the motion drawn ([`Self::set_motion`]); off, nothing reads it.
    motion: bool,
    /// Full-size wet centre output for water diagnostics only.
    water_centre: bool,
    sky: sky::CoreSky,
    sky_look: SkyLook,
    torus_haze_start_worlds: f32,
    torus_haze_ramp_worlds: f32,
    torus_haze_curve: f32,
    torus_haze_enabled: bool,
    cull_haze_laps: bool,
    /// PARTICLE-CORE: the particle pass, between the sky pass and the bloom.
    particles: particles::CoreParticles,
    /// CLOUD-VOXELS: the stored cloud cells and their pass, before the sky pass.
    cloud_layer: cloud_layer::CloudLayer,
    /// MESH-PRIMARY: the mesh primary's pipelines, its meshes once a frame asked for them,
    /// and what changed in the volume since they were last brought up to date.
    mesh_pipes: super::mesh_core::MeshPipelines,
    mesh: Option<super::mesh_core::MeshCore>,
    /// The mesh primary's sample counts taken as offered ([`Self::set_sample_offer`]).
    sample_offer: Option<u32>,
    mesh_stale: MeshStale,
    /// RC-LOD: the mesh primary's far-zoom shading cap (base values in 1080p pixels unless
    /// pinned by [`Self::set_shade_cap`]).
    shade_cap: super::mesh_core::ShadeCap,
    shade_cap_pinned: Option<super::mesh_core::ShadeCap>,
    /// ONE-LIGHT-4: the one-light anchor pinned by [`Self::set_one_light_anchor`] (`None`:
    /// the renderer's `[light] one_light_anchor`).
    one_light_anchor: Option<crate::voxel::OneLightAnchor>,
    /// WATER-FAR-3 diagnostics: [`RenderCore::set_water_floor_room_cap`].
    floor_room_cap: u64,
    /// FAR-512: the mesh primary's extra pass split (its shades a texel a thread; default on).
    split_extra: bool,
    /// FIX-R4: the debug switch [`RenderCore::set_recast_probes`] (default off).
    recast_probes: bool,
    vine_depth_reference: Option<VineDepthReference>,
    /// FAR-512: the plant shade split (its texels lit a texel a thread; default on).
    split_plants: bool,
    /// SKY-CUT: the slicer's sky fan per cell, shared with the mesh primary.
    sky_cut: skycut::SkyCut,
    /// MODELS-SHADOW: the fine models' sun map and the hidden cells ([`fine_sun`]).
    fine_sun: fine_sun::FineSun,
    shadow_cache: Option<life::shadow_tiles::Cache>,
    shadow_rebuild: ShadowRebuild,
    /// VIEW-DISTANCE: the sun raster's laps and terrain quads, last recorded frame.
    sun_counts: (u32, u64),
    map_pipelines: SharedMapPipelines,
    map_failed: bool,
    raster_cull: Option<life::raster_sun::PlantCull>,
    #[cfg(feature = "rtx")]
    raster_receivers: Option<life::fine_hw_sun::FineHwSun>,
    /// FAR-LOOKS: hardware-ray direct sun for fine models, live rigs and body-cube animals.
    #[cfg(feature = "rtx")]
    fine_hw_sun: Option<life::fine_hw_sun::FineHwSun>,
    /// RTX-APP: the hardware sun ([`SunPath::Hardware`]).
    #[cfg(feature = "rtx")]
    hw: HardwareSun,
    /// WATER-RASTER: the water layer, whether the last frame drew the water, and whether the
    /// water's depth output reads "none" everywhere (cleared with the water off).
    water_layer: super::mesh_core::water::WaterLayer,
    /// WATER-FAR's water levers (`cam.opts2.w`): bit 0 the water's extra pass takes its floors
    /// from the mesh, bit 1 its every-pixel shade too ([`RenderCore::set_water_floors`]), bit
    /// 2 the shade works a pixel's third and fourth texels' terms itself
    /// ([`RenderCore::set_water_own_terms`]), bit 3 (a study, off) the shade takes the cap's
    /// borrowed floors ([`RenderCore::set_water_borrowed_floors`]).
    water_far: u32,
    /// FAR-512: whether the passes count their work ([`RenderCore::set_counting`]), kept here
    /// so a mesh core made later counts too.
    counting: bool,
    /// TRI-WHY: whether a counted frame also takes the fine lists' census
    /// ([`RenderCore::set_census_counts`]; on unless told).
    census_counts: bool,
    drew_water: bool,
    /// PICK-GROUND2: the last recorded frame's world is the renderer's now, so
    /// [`Self::record_pick`] may walk it (false from [`Self::rebind`] to the next frame).
    pick_walks: bool,
    water_none: bool,
    water_weather: screen_water::weather::WeatherState,
    water_weather_wind: Option<f32>,
    presentation_clock: screen_water::weather::PresentationClock,
    /// GRASS-5: the meadow's own eased weather, its fixed strength when a capture gives one
    /// ([`RenderCore::set_meadow`]), and the strength the last frame drew.
    meadow_weather: screen_water::weather::WeatherState,
    meadow_wind: Option<f32>,
    meadow_strength: f32,
}

/// RTX-APP: the hardware sun's pipelines once handed in, the acceleration structures over
/// the meshes once a frame drew with it, the last build, and whether the last mesh frame
/// traced its sun in hardware.
#[cfg(feature = "rtx")]
#[derive(Default)]
struct HardwareSun {
    pipes: Option<super::mesh_core::rtx::RtxPipelines>,
    rtx: Option<super::mesh_core::rtx::MeshRtx>,
    last: Option<super::mesh_core::rtx::RtxBuild>,
    drawn: bool,
    /// FAR-512: structures made so far (the plant and figure groups follow them), and whether
    /// the plants' sun is traced in hardware too where the terrain's is (default on).
    epoch: u64,
    plants_off: bool,
    /// WARM-KEY: the terrain quads a frame of the first build makes (`None`:
    /// [`super::mesh_core::rtx::FIRST_BUILD_QUADS`]; 0: all at once).
    first_quads: Option<u64>,
    /// TRACED-PACE: the CPU time of the last mesh frame's hardware sun step (the structures'
    /// sync and the shade passes' swap, [`RenderCore::hardware_sun_frame`]), ms.
    frame_ms: f64,
}

#[cfg(feature = "rtx")]
impl HardwareSun {
    fn remember_build(&mut self, built: super::mesh_core::rtx::RtxBuild) {
        if built.tlas_recreated {
            self.epoch += 1;
        }
        self.last = Some(built);
    }
}

#[cfg(all(test, feature = "rtx"))]
#[test]
fn tlas_slot_replacement_invalidates_plant_bindings() {
    use super::mesh_core::rtx::RtxBuild;
    let mut hw = HardwareSun::default();
    // First TLAS, an ordinary dirty-slot rebuild, an idle sync, then a layout replacement.
    for (built, tlas_recreated, epoch) in [(true, true, 1), (true, false, 1), (false, false, 1), (true, true, 2)] {
        hw.remember_build(RtxBuild { built, tlas_recreated, ..Default::default() });
        assert_eq!(hw.epoch, epoch, "only a different TLAS invalidates the cached plant group");
        assert_eq!(hw.last.unwrap().built, built, "the latest sync's stats survive even when idle");
    }
}

/// What the meshes owe the volume ([`RenderCore::update_tiles`], [`RenderCore::rebuild_bricks`]):
/// brought up to date at the next mesh frame, so the ray primary pays nothing for them.
#[derive(Clone, Debug, Default, PartialEq)]
enum MeshStale {
    #[default]
    Fresh,
    Tiles(Vec<TileBox>),
    All,
}

/// `rcore.wgsl`'s `CoreCam` block, bytes: the one size every primary binds and writes (the
/// mesh primary's own camera buffer too; `core_cam_matches_the_shader` checks it against the
/// shader's struct).
pub(crate) const CAM_BYTES: u64 = 7 * 16 + 64 + 16 + 16 + 16 + 2 * 16;
const REGION_STRIDE: u64 = 256;
const MAX_REGIONS: usize = 64;

/// The primary, refine and sky passes' WGSL: `voxel.wgsl` and its imports, then
/// `rcore.wgsl`, RC-WATER's `rcore_water.wgsl`, then `rcore_sky.wgsl`. (The water layer's
/// kernels are composed after the mesh shade's, `super::mesh_core::water`.)
pub fn source() -> Result<String> {
    Ok(format!(
        "{}\n{}\n{}\n{}\n{}",
        super::shader::compose("voxel.wgsl")?,
        strip_imports(include_str!("../../shaders/rcore.wgsl")),
        strip_imports(include_str!("../../shaders/rcore_water.wgsl")),
        sky::SKY,
        sky::CLOUDS
    ))
}
pub(crate) const POST: &str = include_str!("../../shaders/rcore_post.wgsl");
pub(crate) const BRICKS: &str = concat!(
    include_str!("../../shaders/cell_hash.wgsl"),
    include_str!("../../shaders/rcore_bricks.wgsl"),
);
pub(crate) const BRICK1_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

pub(crate) fn strip_imports(s: &str) -> String {
    s.lines()
        .filter(|l| !l.trim().starts_with("// #import"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn entry(binding: u32, ty: wgpu::BindingType, stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty,
        count: None,
    }
}
const CS: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;
fn sampled(sample_type: wgpu::TextureSampleType, dim: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type,
        view_dimension: dim,
        multisampled: false,
    }
}
fn uint3d() -> wgpu::BindingType {
    sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D3)
}
fn float2d() -> wgpu::BindingType {
    sampled(wgpu::TextureSampleType::Float { filterable: false }, wgpu::TextureViewDimension::D2)
}
fn storage(format: wgpu::TextureFormat, dim: wgpu::TextureViewDimension) -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: dim,
    }
}
fn uniform(dynamic: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: dynamic,
        min_binding_size: None,
    }
}
fn storage_buffer(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn layout(gpu: &Gpu, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> wgpu::BindGroupLayout {
    gpu.device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
}

fn group(gpu: &Gpu, label: &str, layout: &wgpu::BindGroupLayout, resources: &[(u32, wgpu::BindingResource<'_>)]) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

fn image(gpu: &Gpu, label: &str, size: (u32, u32, u32), dim: wgpu::TextureDimension, format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> Image {
    let texture = gpu.texture(
        label,
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: size.2,
        },
        dim,
        format,
        usage,
    );
    let view = texture.create_view(&Default::default());
    Image { texture, view }
}

/// Texel `at` of an Rgba32Uint `texture` copied through `encoder`, submitted and waited for.
fn read_texel(gpu: &Gpu, mut encoder: wgpu::CommandEncoder, texture: &wgpu::Texture, at: (u32, u32)) -> Result<[u32; 4]> {
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core surface texel"),
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: at.0, y: at.1, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
    let px = {
        let bytes = slice
            .get_mapped_range()
            .map_err(|e| anyhow::anyhow!("surface texel readback: {e:?}"))?;
        let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        [word(0), word(1), word(2), word(3)]
    };
    buffer.unmap();
    Ok(px)
}

fn compute(gpu: &Gpu, label: &str, module: &wgpu::ShaderModule, entry_point: &str, layouts: &[Option<&wgpu::BindGroupLayout>], constants: &[(&str, f64)]) -> wgpu::ComputePipeline {
    let layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: layouts,
            immediate_size: 0,
        });
    crate::pipeline_cache::compute_pipeline(
        &gpu.device,
        &wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            module,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            // The app's own driver cache too, so a second process finds the core compiled
            // even when the driver's cache was cleared.
            cache: gpu.disk_pipeline_cache(),
        },
    )
}

fn ceil_div(a: u32, b: u32) -> u32 {
    a.div_ceil(b)
}

fn check_map_support(allowed: wgpu::TextureUsages, limit: u32) -> Result<()> {
    use wgpu::TextureUsages as U;
    ensure!(allowed.contains(U::RENDER_ATTACHMENT | U::COPY_SRC | U::COPY_DST), "depth format lacks attachment or copy support");
    ensure!(limit >= fine_sun::MAP, "texture limit below sun map size");
    Ok(())
}

struct MapPipelines {
    raster: life::raster_sun::Pipelines,
    tiles: life::shadow_tiles::Pipes,
}

// None inside the cell means compilation failed. A frame only reads the cell.
type SharedMapPipelines = std::sync::Arc<std::sync::OnceLock<Option<MapPipelines>>>;

/// The render core's shader pipelines and their bind group layouts: everything
/// [`RenderCore::new`] compiles, built on their own so an app can compile them ahead of the
/// first free frame, on a thread of its own (RCG-WARM; on a cold driver cache the core's
/// shader takes the driver up to a minute). Cheap to clone (wgpu handles). They fit any
/// renderer on the same device with the same world layout, effect switches and plant
/// drawing ([`Self::fits`]). The life passes' compile with them (WARM-LIFE).
#[derive(Clone)]
pub struct CorePipelines {
    map_pipelines: SharedMapPipelines,
    /// The device they were compiled on ([`Gpu::id`]).
    device: u64,
    world_layout: wgpu::BindGroupLayout,
    spec: [bool; super::shader::SPEC_IDS],
    /// WRAP-RENDER: compiled for a torus ([`Self::wrap_z`]).
    wrap_z: bool,
    primary: wgpu::ComputePipeline,
    refine: wgpu::ComputePipeline,
    /// PICK-GROUND: the one-thread pick ([`RenderCore::record_pick`]) and its group's layout.
    pick: wgpu::ComputePipeline,
    flag: wgpu::ComputePipeline,
    resolve: wgpu::RenderPipeline,
    resolve_hdr: wgpu::RenderPipeline,
    level1: wgpu::ComputePipeline,
    level2: wgpu::ComputePipeline,
    cam_layout: wgpu::BindGroupLayout,
    primary_layout: wgpu::BindGroupLayout,
    refine_layout: wgpu::BindGroupLayout,
    flag_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    /// REAL-LIGHT + HDR-OUTPUT: the resolve's tone and HDR uniform block (`rcore_post.wgsl`'s
    /// `resolveTone`, group 1).
    tone_layout: wgpu::BindGroupLayout,
    build1_layout: wgpu::BindGroupLayout,
    build2_layout: wgpu::BindGroupLayout,
    region_layout: wgpu::BindGroupLayout,
    pick_layout: wgpu::BindGroupLayout,
    sky: sky::SkyPipelines,
    particles: particles::ParticlePipelines,
    clouds: cloud_layer::CloudPipelines,
    life: life::LifePipelines,
    fine: fine::FinePipelines,
    /// MESH-PRIMARY's, at [`super::mesh_core::MeshPipelines::WARM_SAMPLES`], with the water
    /// layer's (WATER-RASTER).
    mesh: super::mesh_core::MeshPipelines,
    sky_cut: skycut::SkyCutPipelines,
    temporal: temporal::Pipelines,
    upscale: upscale::Pipelines,
    image_aa: image_aa::Pipelines,
}

impl CorePipelines {
    /// The core shader's specialisation for `p`: the walk's effect switches for the lit tier.
    pub fn spec_of(p: &VoxelParams) -> [bool; super::shader::SPEC_IDS] {
        let mut spec = [false; super::shader::SPEC_IDS];
        for (i, &v) in p.effects.spec_constants(p.lit).iter().enumerate() {
            spec[i] = v != 0;
        }
        spec[11] = true;
        spec[super::shader::FEED_LIFE] = p.plants.is_some_and(|m| m.feed_life);
        spec
    }

    /// The world layout these were compiled against.
    pub fn world_layout(&self) -> &wgpu::BindGroupLayout {
        &self.world_layout
    }
    /// The effect switches these were compiled for ([`Self::spec_of`]).
    pub fn spec(&self) -> [bool; super::shader::SPEC_IDS] {
        self.spec
    }
    /// WRAP-RENDER: whether these were compiled for a world that wraps in z too (a torus,
    /// [`VoxelParams::wrap_z`]: `WRAP_Z` set in every pass).
    pub fn wrap_z(&self) -> bool {
        self.wrap_z
    }
    /// The mesh primary's pipelines among these (what the hardware sun's are compiled for,
    /// RTX-APP: `mesh_core::rtx::RtxPipelines::build`).
    pub fn mesh(&self) -> &super::mesh_core::MeshPipelines {
        &self.mesh
    }
    /// Whether the life passes are built for `p`'s renderer drawing plants as models (the
    /// plant pass's pipelines then compile too).
    pub fn plant_models_of(p: &VoxelParams) -> bool {
        p.plants.is_some()
    }
    /// Whether these carry the plant pass's pipelines ([`Self::plant_models_of`]).
    pub fn plant_models(&self) -> bool {
        self.life.plant_models()
    }

    /// Whether these pipelines draw `renderer`'s world: the same device (wgpu numbers
    /// layouts per instance, so another device's can compare equal), the same world layout
    /// (layouts are shared by their entries on a device), the same effect switches, and
    /// plants drawn as models or not alike.
    pub fn fits(&self, renderer: &VoxelRenderer) -> bool {
        let p = renderer.params();
        self.device == renderer.device_id()
            && self.world_layout == *renderer.world_layout()
            && self.spec == Self::spec_of(&p)
            && self.wrap_z == p.wrap_z
            && self.plant_models() == Self::plant_models_of(&p)
    }

    /// Compile the core's pipelines for worlds of `world_layout` drawn with `p`'s effect
    /// switches (the lit tier only), with the life passes' for `p`'s plant drawing. Blocks
    /// for as long as the driver takes; safe on any thread (the device is shared).
    pub fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, p: &VoxelParams) -> Result<Self> {
        let pipes = Self::build_base(gpu, world_layout, p)?;
        pipes.warm_map(gpu);
        Ok(pipes)
    }

    /// Publish the march first so the hosted frame can draw during the map build.
    pub fn build_base(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, p: &VoxelParams) -> Result<Self> {
        Self::build_base_with_water(gpu, world_layout, p, None)
    }

    /// The app warms the water it will draw. Tools without an initial look warm both.
    pub fn build_base_with_water(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, p: &VoxelParams, water: Option<&CoreLook>) -> Result<Self> {
        ensure!(p.lit, "the render core draws the lit tier");
        let spec_bits = Self::spec_of(p);
        let made = gpu.validated("the render core's pipelines", || {
            crate::pipeline_cache::compile_turn(|| Self::compile(gpu, world_layout, spec_bits, p.wrap_z, Self::plant_models_of(p), water))
        })?;
        gpu.check_alive()?;
        Ok(made)
    }

    pub fn map_warm_finished(&self) -> bool { self.map_pipelines.get().is_some() }

    /// Compile once per published core key. Only warm-up workers (or synchronous
    /// tool constructors) enter this method. Frames read the result with get().
    pub fn warm_map(&self, gpu: &Gpu) {
        self.map_pipelines.get_or_init(|| {
            let at = std::time::Instant::now();
            let build = || -> Result<MapPipelines> {
                let supported = gpu.adapter.get_texture_format_features(fine_sun::MAP_FORMAT);
                check_map_support(supported.allowed_usages, gpu.device.limits().max_texture_dimension_2d)?;
                Ok(MapPipelines {
                    raster: life::raster_sun::Pipelines::new(gpu, &self.world_layout, &self.life, Specialization(self.spec), self.wrap_z)?,
                    tiles: life::shadow_tiles::Pipes::new(gpu, &self.world_layout, self.wrap_z)?,
                })
            };
            let (result, fault) = crate::pipeline_cache::compile_turn(|| gpu.scoped(build));
            match fault.map_or(result, |e| Err(anyhow::anyhow!(e))) {
                Ok(pipes) => {
                    eprintln!("cubarium: sun map pipelines compiled in {:.1} ms", at.elapsed().as_secs_f64() * 1000.);
                    Some(pipes)
                }
                Err(e) => {
                    eprintln!("cubarium: using traced sun because sun map pipelines are unavailable: {}", format!("{e:#}").split_whitespace().collect::<Vec<_>>().join(" "));
                    None
                }
            }
        });
    }

    fn compile(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, spec_bits: [bool; super::shader::SPEC_IDS], wrap_z: bool, plant_models: bool, water: Option<&CoreLook>) -> Result<Self> {
        let shared = Shared::new(gpu, spec_bits, wrap_z)?;
        let constants = shared.constants();
        // The two big ones side by side: a cold driver compiles each on one thread, ~40 s
        // apiece on the desktop (2026-10-20). Error scopes are per thread, so each has its own.
        // The life passes' beside them (WARM-LIFE: ~7 s cold on the frame path before).
        // The mesh path builds the selected water and terrain shades together for
        // each sample count. Under `pipeline_cache::serial_compiles` the fallbacks
        // below build each in turn.
        let (primary, refine, pick, life, mesh) = std::thread::scope(|s| {
            use crate::pipeline_cache::spawn_compile;
            let life_build = || shared.life(gpu, world_layout, plant_models);
            let life = spawn_compile(s, "cubarium-core-life", life_build);
            let mesh_build = || shared.mesh(gpu, world_layout, water);
            let mesh = spawn_compile(s, "cubarium-core-mesh", mesh_build);
            let refine = spawn_compile(s, "cubarium-core-refine", || shared.refine(gpu, world_layout));
            let pick = spawn_compile(s, "cubarium-core-pick", || shared.pick(gpu, world_layout));
            let primary = shared.primary(gpu, world_layout);
            let refine = match refine {
                Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the core refine compile panicked")).and_then(|r| r),
                // No thread to spare: compile it here.
                Err(_) => shared.refine(gpu, world_layout),
            };
            let pick = match pick {
                Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the core pick compile panicked")).and_then(|r| r),
                Err(_) => shared.pick(gpu, world_layout),
            };
            let life = match life {
                Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the core life compile panicked")).and_then(|r| r),
                Err(_) => life_build(),
            };
            let mesh = match mesh {
                Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the core mesh compile panicked")).and_then(|r| r),
                Err(_) => mesh_build(),
            };
            (primary, refine, pick, life, mesh)
        });
        let (primary, refine, pick, life, mesh) = (primary?, refine?, pick?, life?, mesh?);
        let Rest { flag, sky, particles, clouds, sky_cut, level1, level2, resolve, resolve_hdr, fine, temporal, upscale, image_aa } = shared.rest(gpu, world_layout, &constants)?;
        let Shared { cam_layout, primary_layout, refine_layout, flag_layout, resolve_layout, tone_layout, build1_layout, build2_layout, region_layout, pick_layout, .. } = shared;
        Ok(Self {
            map_pipelines: Default::default(),
            device: gpu.id(),
            world_layout: world_layout.clone(),
            spec: spec_bits,
            wrap_z,
            primary,
            refine,
            pick,
            flag,
            resolve,
            resolve_hdr,
            level1,
            level2,
            cam_layout,
            primary_layout,
            refine_layout,
            flag_layout,
            resolve_layout,
            tone_layout,
            build1_layout,
            build2_layout,
            region_layout,
            pick_layout,
            sky,
            particles,
            clouds,
            life,
            fine,
            temporal,
            upscale,
            image_aa,
            mesh,
            sky_cut,
        })
    }

    /// CORE-3070: compile only `parts` of the core's pipelines for `p`, for separating a
    /// driver compiler crash: `primary`, `refine`, `life` (the life passes'), `mesh` (the mesh
    /// primary's and the water layer's), `rest` (flag, sky, particles, sky cut, bricks,
    /// resolve, fine models, temporal and image AA), or `full` ([`Self::build`] as the app compiles them). `concurrent`: each part
    /// on a thread of its own at once; otherwise in the order given on this thread. Each part
    /// validates on its own thread; the pipelines are dropped. Returns each part's wall ms.
    pub fn probe(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, p: &VoxelParams, parts: &[&str], concurrent: bool) -> Result<Vec<(String, f64)>> {
        ensure!(p.lit, "the render core draws the lit tier");
        let (spec_bits, wrap_z, plant_models) = (Self::spec_of(p), p.wrap_z, Self::plant_models_of(p));
        let shared = Shared::new(gpu, spec_bits, wrap_z)?;
        let constants = shared.constants();
        let run = |part: &str| -> Result<(String, f64)> {
            let start = std::time::Instant::now();
            // `build` takes its own compile turn (the turn's lock is not reentrant).
            use crate::pipeline_cache::compile_turn as turn;
            match part {
                "full" => drop(Self::build(gpu, world_layout, p)?),
                "primary" => drop(turn(|| shared.primary(gpu, world_layout))?),
                "refine" => drop(turn(|| shared.refine(gpu, world_layout))?),
                "pick" => drop(turn(|| shared.pick(gpu, world_layout))?),
                "life" => drop(turn(|| shared.life(gpu, world_layout, plant_models))?),
                "mesh" => drop(turn(|| shared.mesh(gpu, world_layout, None))?),
                "rest" => drop(turn(|| gpu.validated("core rest", || shared.rest(gpu, world_layout, &constants)))?),
                other => anyhow::bail!("no core part {other:?} (primary, refine, pick, life, mesh, rest, full)"),
            }
            gpu.check_alive()?;
            Ok((part.to_owned(), start.elapsed().as_secs_f64() * 1000.0))
        };
        if !concurrent {
            return parts.iter().map(|part| run(part)).collect();
        }
        let run = &run;
        std::thread::scope(|s| {
            let threads: Vec<_> = parts
                .iter()
                .map(|&part| std::thread::Builder::new().name(format!("probe-{part}")).spawn_scoped(s, move || run(part)))
                .collect::<std::io::Result<_>>()?;
            threads
                .into_iter()
                .map(|t| t.join().map_err(|_| anyhow::anyhow!("a probe compile panicked")).and_then(|r| r))
                .collect()
        })
    }
}

/// The modules, pipeline constants and bind group layouts every part of
/// [`CorePipelines::compile`] shares.
struct Shared {
    source: String,
    constants: Vec<(String, f64)>,
    spec_bits: [bool; super::shader::SPEC_IDS],
    wrap_z: bool,
    core_module: core_modules::CoreShader,
    post_module: wgpu::ShaderModule,
    bricks_module: wgpu::ShaderModule,
    cam_layout: wgpu::BindGroupLayout,
    primary_layout: wgpu::BindGroupLayout,
    refine_layout: wgpu::BindGroupLayout,
    flag_layout: wgpu::BindGroupLayout,
    resolve_layout: wgpu::BindGroupLayout,
    /// REAL-LIGHT + HDR-OUTPUT: the resolve's tone and HDR uniform block (`rcore_post.wgsl`'s
    /// `resolveTone`, group 1).
    tone_layout: wgpu::BindGroupLayout,
    build1_layout: wgpu::BindGroupLayout,
    build2_layout: wgpu::BindGroupLayout,
    region_layout: wgpu::BindGroupLayout,
    pick_layout: wgpu::BindGroupLayout,
}

/// What [`Shared::rest`] compiles: the core's small pipelines.
struct Rest {
    flag: wgpu::ComputePipeline,
    sky: sky::SkyPipelines,
    particles: particles::ParticlePipelines,
    clouds: cloud_layer::CloudPipelines,
    sky_cut: skycut::SkyCutPipelines,
    level1: wgpu::ComputePipeline,
    level2: wgpu::ComputePipeline,
    resolve: wgpu::RenderPipeline,
    resolve_hdr: wgpu::RenderPipeline,
    fine: fine::FinePipelines,
    temporal: temporal::Pipelines,
    upscale: upscale::Pipelines,
    image_aa: image_aa::Pipelines,
}

impl Shared {
    fn new(gpu: &Gpu, spec_bits: [bool; super::shader::SPEC_IDS], wrap_z: bool) -> Result<Self> {
        let source = source()?;
        let module = naga::front::wgsl::parse_str(&source)
            .map_err(|e| anyhow::anyhow!("rcore.wgsl: {}", e.emit_to_string(&source)))?;
        let constants = super::shader::constants_for(&module, Specialization(spec_bits), wrap_z);
        let core_module = core_modules::CoreShader::new(gpu, "render core", source.clone());
        let post_module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("render core post"),
            source: wgpu::ShaderSource::Wgsl(POST.into()),
        });
        let bricks_module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("render core bricks"),
            source: wgpu::ShaderSource::Wgsl(BRICKS.into()),
        });
        use wgpu::TextureFormat as F;
        use wgpu::TextureViewDimension as V;
        let cam_layout = layout(gpu, "core camera", &[
            entry(0, uniform(false), CS),
            entry(1, uint3d(), CS),
            entry(2, uint3d(), CS),
            skycut::layout_entry(CS),
            fine_sun::layout_entry(CS),
        ]);
        let primary_layout = layout(gpu, "core primary outputs", &[
            entry(0, storage(F::Rgba16Float, V::D2), CS),
            entry(1, storage(F::Rg32Float, V::D2), CS),
            entry(2, storage(F::Rgba32Uint, V::D2), CS),
            entry(3, storage(F::Rg32Float, V::D2), CS),
        ]);
        let refine_layout = layout(gpu, "core refine", &[
            entry(4, storage_buffer(true), CS),
            entry(5, storage(F::Rgba16Float, V::D2), CS),
            entry(6, float2d(), CS),
            entry(7, sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
        ]);
        let flag_layout = layout(gpu, "core flag", &[
            entry(0, float2d(), CS),
            entry(1, storage(F::Rgba16Float, V::D2), CS),
            entry(2, storage_buffer(false), CS),
            entry(3, uniform(false), CS),
            entry(4, float2d(), CS),
        ]);
        let resolve_layout = layout(gpu, "core resolve", &[entry(0, float2d(), wgpu::ShaderStages::FRAGMENT)]);
        let tone_layout = layout(gpu, "core resolve tone", &[entry(0, uniform(false), wgpu::ShaderStages::FRAGMENT)]);
        let build1_layout = layout(gpu, "core bricks 1", &[
            entry(0, uint3d(), CS),
            entry(1, storage(BRICK1_FORMAT, V::D3), CS),
        ]);
        let build2_layout = layout(gpu, "core bricks 2", &[
            entry(0, uint3d(), CS),
            entry(1, storage(F::R32Uint, V::D3), CS),
        ]);
        let region_layout = layout(gpu, "core brick region", &[entry(0, uniform(true), CS)]);
        let pick_layout = layout(gpu, "core pick", &[
            entry(60, sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(61, storage(F::Rgba32Uint, V::D2), CS),
            entry(62, uniform(true), CS),
        ]);
        Ok(Self {
            source,
            constants,
            spec_bits,
            wrap_z,
            core_module,
            post_module,
            bricks_module,
            cam_layout,
            primary_layout,
            refine_layout,
            flag_layout,
            resolve_layout,
            tone_layout,
            build1_layout,
            build2_layout,
            region_layout,
            pick_layout,
        })
    }

    fn constants(&self) -> Vec<(&str, f64)> {
        self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect()
    }

    fn primary(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout) -> Result<wgpu::ComputePipeline> {
        let constants = self.constants();
        let (module, constants) = self.core_module.for_pipeline(gpu, &["primary"], &constants);
        gpu.validated("core primary", || {
            Ok(compute(gpu, "core primary", &module, "primary",
                &[Some(world_layout), Some(&self.cam_layout), Some(&self.primary_layout)], constants))
        })
    }

    fn refine(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout) -> Result<wgpu::ComputePipeline> {
        let constants = self.constants();
        let (module, constants) = self.core_module.for_pipeline(gpu, &["refine"], &constants);
        gpu.validated("core refine", || {
            Ok(compute(gpu, "core refine", &module, "refine",
                &[Some(world_layout), Some(&self.cam_layout), Some(&self.refine_layout)], constants))
        })
    }

    /// PICK-GROUND: the one-thread pick ([`RenderCore::record_pick`]): the primary's walk alone.
    fn pick(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout) -> Result<wgpu::ComputePipeline> {
        let constants = self.constants();
        let (module, constants) = self.core_module.for_pipeline(gpu, &["pickGround"], &constants);
        gpu.validated("core pick", || {
            Ok(compute(gpu, "core pick", &module, "pickGround",
                &[Some(world_layout), Some(&self.cam_layout), Some(&self.pick_layout)], constants))
        })
    }

    fn life(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, plant_models: bool) -> Result<life::LifePipelines> {
        life::LifePipelines::build(gpu, world_layout, Specialization(self.spec_bits), self.wrap_z, plant_models)
    }

    fn mesh(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, water: Option<&CoreLook>) -> Result<super::mesh_core::MeshPipelines> {
        super::mesh_core::MeshPipelines::build_with_water(gpu, world_layout, &self.cam_layout, self.spec_bits, self.wrap_z, true, water)
    }

    /// The small ones, after the big ones (validated by the caller's scope, as before).
    fn rest(&self, gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, constants: &[(&str, f64)]) -> Result<Rest> {
        use wgpu::TextureFormat as F;
        let flag = compute(gpu, "core flag", &self.post_module, "flag", &[Some(&self.flag_layout)], &[]);
        let sky = sky::SkyPipelines::build(gpu, self.core_module.wgsl(), world_layout, &self.cam_layout, constants);
        let particles = gpu.validated("core particles", || particles::ParticlePipelines::build(gpu, world_layout, constants))?;
        let clouds = gpu.validated("core cloud cells", || cloud_layer::CloudPipelines::build(gpu, world_layout, constants))?;
        let sky_cut = gpu.validated("core sky cut", || skycut::SkyCutPipelines::build(gpu, world_layout, &self.source, constants))?;
        let level1 = compute(gpu, "core bricks 1", &self.bricks_module, "level1",
            &[Some(&self.build1_layout), None, Some(&self.region_layout)], &[]);
        let level2 = compute(gpu, "core bricks 2", &self.bricks_module, "level2",
            &[None, Some(&self.build2_layout), Some(&self.region_layout)], &[]);
        let vertex = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen"),
            source: wgpu::ShaderSource::Wgsl(super::shader::Shader::Fullscreen.runtime_source().into()),
        });
        let resolve_pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("core resolve"),
            bind_group_layouts: &[Some(&self.resolve_layout), Some(&self.tone_layout)],
            immediate_size: 0,
        });
        let resolve = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("core resolve"),
            layout: Some(&resolve_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.post_module,
                entry_point: Some("resolve"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: F::Rgba8UnormSrgb,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        });
        let resolve_hdr = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("core resolve hdr"),
            layout: Some(&resolve_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.post_module,
                entry_point: Some("resolve_hdr"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: F::Rgba16Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        });
        let fine = fine::FinePipelines::build(gpu, world_layout, self.spec_bits, self.wrap_z)?;
        let temporal = temporal::Pipelines::build(gpu);
        let upscale = upscale::Pipelines::build(gpu);
        let image_aa = image_aa::Pipelines::build(gpu);
        Ok(Rest { flag, sky, particles, clouds, sky_cut, level1, level2, resolve, resolve_hdr, fine, temporal, upscale, image_aa })
    }
}

/// REAL-LIGHT: the resolve's tone uniform (`rcore_post.wgsl`'s `resolveTone.tone`): on (1) with
/// the real light, the curve's start and its desaturation.
pub fn tone_row(model: crate::weather::LightModel, real: &crate::weather::RealLight) -> [f32; 4] {
    let on = model == crate::weather::LightModel::Real;
    [if on { 1.0 } else { 0.0 }, real.tone_start, real.tone_desaturate, 0.0]
}

/// REAL-LIGHT + HDR-OUTPUT: the resolve's combined group 1 uniform block (`rcore_post.wgsl`'s
/// `ResolveTone`): `[tone_row, hdr.uniform_params()]` (32 bytes).
pub fn resolve_tone_uniform(
    model: crate::weather::LightModel,
    real: &crate::weather::RealLight,
    hdr: hdr::HdrOutput,
) -> [[f32; 4]; 2] {
    [tone_row(model, real), hdr.uniform_params()]
}

/// CORE-3070: naga's SPIR-V for each of the core module's entry points (`primary`, `refine`,
/// the sky's ...), specialised for `spec_bits` and `wrap_z`, the way wgpu's Vulkan backend
/// writes it for a robustness2 device (`super::inline::spirv_options`; bindings as written,
/// where wgpu would remap them by the pipeline layout). CPU only.
pub fn core_spirv(spec_bits: [bool; super::shader::SPEC_IDS], wrap_z: bool) -> Result<Vec<(String, Vec<u32>)>> {
    let source = source()?;
    let module = naga::front::wgsl::parse_str(&source)
        .map_err(|e| anyhow::anyhow!("rcore.wgsl: {}", e.emit_to_string(&source)))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| anyhow::anyhow!("rcore.wgsl: {}", e.emit_to_string(&source)))?;
    let constants: naga::back::PipelineConstants =
        super::shader::constants_for(&module, Specialization(spec_bits), wrap_z).into_iter().collect();
    let words = super::inline::write_spirv(&module, &info, &constants, &super::inline::spirv_options(true))?;
    let names: Vec<String> = if module.overrides.is_empty() {
        vec!["all".to_owned()]
    } else {
        module.entry_points.iter().map(|e| e.name.clone()).collect()
    };
    Ok(names.into_iter().zip(words).collect())
}

/// Reference paths for the headless single-sample picture comparison.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum VineDepthReference {
    Terrain,
    Figure,
}

impl RenderCore {
    /// The camera group (`rcore.wgsl`'s group 1): the camera block, the bricks, the sky cut's
    /// cells.
    fn cam_group_of(gpu: &Gpu, layout: &wgpu::BindGroupLayout, cam: &wgpu::Buffer, bricks: (&wgpu::TextureView, &wgpu::TextureView), cells: &wgpu::Buffer, extra: &wgpu::Buffer) -> wgpu::BindGroup {
        group(gpu, "core camera", layout, &[
            (0, cam.as_entire_binding()),
            (1, wgpu::BindingResource::TextureView(bricks.0)),
            (2, wgpu::BindingResource::TextureView(bricks.1)),
            (skycut::BINDING, cells.as_entire_binding()),
            (fine_sun::BINDING, extra.as_entire_binding()),
        ])
    }

    /// RF-VRAM: the camera groups (the core's and the plant pass's) made again with the sky
    /// cut's cells when they hold an older generation: the first cut makes the cells
    /// ([`skycut::SkyCut::ensure`]), before the passes that read them.
    fn follow_sky_cut(&mut self, gpu: &Gpu) {
        let (cells, generation) = self.sky_cut.cells();
        if generation != self.sky_cut_gen {
            self.cam_group = Self::cam_group_of(gpu, &self.cam_layout, &self.cam_buffer, (&self.bricks.l1.view, &self.bricks.l2.view), &cells, &self.fine_sun.buffer);
            self.sky_cut_gen = generation;
        }
        self.life.follow_sky_cut(gpu, &cells, generation);
    }

    /// The core for `renderer`'s world, which must have finished a frame (the world
    /// inputs' layout and its effect switches). Builds the bricks.
    pub fn new(gpu: &Gpu, renderer: &VoxelRenderer) -> Result<Self> {
        let pipes = CorePipelines::build(gpu, renderer.world_layout(), &renderer.params())?;
        Self::with_pipelines(gpu, renderer, &pipes)
    }

    /// [`Self::new`] with pipelines already compiled ([`CorePipelines::build`], ahead of
    /// need and off the frame path): only the bricks and buffers are made here.
    pub fn with_pipelines(gpu: &Gpu, renderer: &VoxelRenderer, pipes: &CorePipelines) -> Result<Self> {
        let p = renderer.params();
        ensure!(
            pipes.device == gpu.id() && pipes.fits(renderer),
            "these render core pipelines were built for another device, world layout, effect set or plant drawing"
        );
        renderer
            .world_inputs()
            .context("the renderer has not finished a frame yet")?;
        let world_size = (p.width, p.height, p.depth);
        ensure!(p.width < 4096 && p.height <= 512 && p.depth < 2048, "the surface output packs cells in 12/9/11 bits");
        let CorePipelines {
            primary,
            refine,
            pick,
            flag,
            resolve,
            resolve_hdr,
            level1,
            level2,
            cam_layout,
            primary_layout,
            refine_layout,
            flag_layout,
            resolve_layout,
            tone_layout,
            build1_layout,
            build2_layout,
            region_layout,
            pick_layout,
            sky: sky_pipes,
            mesh: mesh_pipes,
            fine: fine_pipes,
            temporal: temporal_pipes,
            upscale: upscale_pipes,
            image_aa: image_aa_pipes,
            sky_cut: sky_cut_pipes,
            ..
        } = pipes.clone();
        let sky = sky::CoreSky::new(gpu, &sky_pipes);
        use wgpu::TextureFormat as F;

        let dims1 = (ceil_div(p.width, 4), ceil_div(p.height, 4), ceil_div(p.depth, 4));
        let dims2 = (ceil_div(dims1.0, 4), ceil_div(dims1.1, 4), ceil_div(dims1.2, 4));
        // COPY_SRC: the RTX trial reads the bricks back for its acceleration structures.
        let brick_usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC;
        let l1 = image(gpu, "core bricks 4", dims1, wgpu::TextureDimension::D3, BRICK1_FORMAT, brick_usage);
        let l2 = image(gpu, "core bricks 16", dims2, wgpu::TextureDimension::D3, F::R32Uint, brick_usage);
        let build1 = group(gpu, "core bricks 1", &build1_layout, &[
            (0, wgpu::BindingResource::TextureView(renderer.light_volume_view())),
            (1, wgpu::BindingResource::TextureView(&l1.view)),
        ]);
        let build2 = group(gpu, "core bricks 2", &build2_layout, &[
            (0, wgpu::BindingResource::TextureView(&l1.view)),
            (1, wgpu::BindingResource::TextureView(&l2.view)),
        ]);
        let cam_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core camera"),
            size: CAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let post_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core flag"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tone_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core resolve tone"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tone_group = group(gpu, "core resolve tone", &tone_layout, &[(0, tone_buffer.as_entire_binding())]);
        let region_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core brick regions"),
            size: REGION_STRIDE * 2 * MAX_REGIONS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let region_group = group(gpu, "core brick region", &region_layout, &[(
            0,
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &region_buffer,
                offset: 0,
                size: wgpu::BufferSize::new(48),
            }),
        )]);
        let sky_cut = skycut::SkyCut::new(gpu, &sky_cut_pipes, world_size, p.wrap_z, (&l1.view, &l2.view))?;
        let (cells, sky_cut_gen) = sky_cut.cells();
        let fine_sun = fine_sun::FineSun::new(gpu, [p.width, p.height, p.depth]);
        let cam_group = Self::cam_group_of(gpu, &cam_layout, &cam_buffer, (&l1.view, &l2.view), &cells, &fine_sun.buffer);
        let head_read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core refine count"),
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let life = life::Life::new(gpu, renderer, &pipes.life, &cam_buffer, (&l1.view, &l2.view), &sky_cut, &fine_sun.buffer)?;
        let particles = particles::CoreParticles::new(gpu, &pipes.particles, &cam_buffer, p.wrap_z);
        let cloud_layer = cloud_layer::CloudLayer::new(gpu, &pipes.clouds, &cam_buffer);
        let water_layer = super::mesh_core::water::WaterLayer::new(gpu, &mesh_pipes, [p.width, p.height, p.depth]);
        gpu.check_alive()?;
        let mut core = Self {
            plan_marks: Default::default(),
            plan_pass: None,
            sensor_pass: None,
            drew_plan: false,
            world_size,
            wrap_z: p.wrap_z,
            primary,
            refine,
            pick: Pick::new(gpu, pick, pick_layout),
            flag,
            resolve,
            resolve_hdr,
            level1,
            level2,
            primary_layout,
            refine_layout,
            flag_layout,
            resolve_layout,
            cam_buffer,
            post_buffer,
            tone_buffer,
            tone_group,
            region_buffer,
            region_group,
            cam_group,
            cam_layout,
            sky_cut_gen,
            bricks: Bricks {
                l1,
                l2,
                dims1,
                build1_layout: build1_layout.clone(),
                build1,
                build2,
            },
            life,
            fine_pipes,
            fine: None,
            fine_helpers: None,
            targets: None,
            target_generation: 0,
            head_read,
            timing: super::timing::Timing::default(),
            record_cpu_us: [0; STAMPS as usize],
            cut: None,
            figure_plan_us: 0,
            brick_timing: super::timing::Timing::default(),
            prev_view_proj: None,
            prev_bend: None,
            temporal_pipes,
            fit_plant_cap: None,
            temporal: None,
            fsr_refused: None,
            upscale_pipes,
            upscale: None,
            image_aa_pipes,
            image_aa: None,
            cam_centred: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core camera centred"),
                size: CAM_BYTES,
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            life_clock: None,
            fine_clock: 0.0,
            meadow_clock: 0.0,
            levels_by_render_px: std::env::var("CUBARIUM_LEVELS_BY").is_ok_and(|v| v == "render"),
            scene_draws: 0,
            motion: false,
            water_centre: false,
            sky,
            sky_look: SkyLook::default(),
            particles,
            cloud_layer,
            mesh_pipes,
            mesh: None,
            sample_offer: None,
            mesh_stale: MeshStale::Fresh,
            torus_haze_start_worlds: p.torus_haze_start_worlds,
            torus_haze_ramp_worlds: p.torus_haze_ramp_worlds,
            torus_haze_curve: p.torus_haze_curve,
            torus_haze_enabled: p.torus_haze_enabled,
            cull_haze_laps: true,
            shade_cap: super::mesh_core::ShadeCap {
                texels: p.shade_cap_texels,
                under_px: p.shade_cap_under_px,
                plants_under_px: p.shade_cap_plants_under_px,
                ..super::mesh_core::ShadeCap::default()
            },
            shade_cap_pinned: None,
            one_light_anchor: None,
            floor_room_cap: 0,
            split_extra: true,
            recast_probes: false,
            vine_depth_reference: None,
            split_plants: true,
            sky_cut,
            fine_sun,
            shadow_cache: None,
            shadow_rebuild: ShadowRebuild::default(),
            sun_counts: (0, 0),
            map_pipelines: pipes.map_pipelines.clone(),
            map_failed: false,
            raster_cull: None,
            #[cfg(feature = "rtx")]
            raster_receivers: None,
            #[cfg(feature = "rtx")]
            fine_hw_sun: None,
            #[cfg(feature = "rtx")]
            hw: HardwareSun::default(),
            water_layer,
            water_far: 7,
            counting: false,
            census_counts: true,
            drew_water: false,
            pick_walks: false,
            water_none: false,
            water_weather: Default::default(),
            water_weather_wind: None,
            presentation_clock: Default::default(),
            meadow_weather: Default::default(),
            meadow_wind: None,
            meadow_strength: 0.0,
        };
        core.rebuild_bricks(gpu)?;
        Ok(core)
    }

    /// Rebuild the whole brick hierarchy from the uploaded cells; its GPU time, ms.
    pub fn rebuild_bricks(&mut self, gpu: &Gpu) -> Result<Option<f64>> {
        self.mesh_stale_under(None);
        self.water_layer.mark_stale();
        let all = self.bricks.dims1;
        self.patch(gpu, &[((0, 0, 0), all)], TerrainChange::Unknown)
    }

    /// Rebuild the bricks under `tiles` (dirty boxes of cells, every level), after the cells
    /// they hold were uploaded; its GPU time, ms. More boxes than the region table holds
    /// rebuild everything.
    pub fn update_tiles(&mut self, gpu: &Gpu, tiles: &[TileBox]) -> Result<Option<f64>> {
        self.update_tiles_with(gpu, tiles, TerrainChange::Unknown)
    }

    /// [`Self::update_tiles`], told what the terrain did under the tiles
    /// ([`Self::record_tiles_with`]).
    pub fn update_tiles_with(&mut self, gpu: &Gpu, tiles: &[TileBox], terrain: TerrainChange<'_>) -> Result<Option<f64>> {
        match self.tile_regions(tiles) {
            Some(regions) => {
                self.mesh_stale_under(Some(tiles));
                // WATER-RASTER: the water's surfaces are rebuilt over the new cells (the
                // chunks they touch, WATER-SPEED).
                if !regions.is_empty() {
                    self.water_layer.mark_tiles(tiles);
                }
                self.patch(gpu, &regions, terrain)
            }
            None => self.rebuild_bricks(gpu),
        }
    }

    /// The mesh primary's chunks under `tiles` (`None`: all) are behind the cells.
    fn mesh_stale_under(&mut self, tiles: Option<&[TileBox]>) {
        if self.mesh.is_none() {
            return;
        }
        match (tiles, &mut self.mesh_stale) {
            (None, stale) => *stale = MeshStale::All,
            (Some(_), MeshStale::All) => {}
            (Some(tiles), MeshStale::Tiles(t)) => t.extend_from_slice(tiles),
            (Some(tiles), stale) => *stale = MeshStale::Tiles(tiles.to_vec()),
        }
    }

    /// The level-1 brick regions under `tiles`, or `None` when they are more than the region
    /// table holds (rebuild everything).
    fn tile_regions(&self, tiles: &[TileBox]) -> Option<Vec<((u32, u32, u32), (u32, u32, u32))>> {
        let (w, _, d) = self.world_size;
        // A wrapped range `r` round `n` as one or two plain spans.
        let round = |r: &std::ops::Range<u32>, n: u32| -> Vec<(u32, u32)> {
            let (a, b) = (r.start % n, r.start % n + (r.end - r.start).min(n));
            if b <= n { vec![(a, b)] } else { vec![(a, n), (0, b - n)] }
        };
        let mut regions = Vec::new();
        for tile in tiles {
            let zs = if self.wrap_z {
                if tile.z.start >= tile.z.end {
                    continue;
                }
                round(&tile.z, d)
            } else {
                let (z0, z1) = (tile.z.start.min(d), tile.z.end.min(d));
                if z0 >= z1 {
                    continue;
                }
                vec![(z0, z1)]
            };
            if tile.x.start >= tile.x.end {
                continue;
            }
            for &(z0, z1) in &zs {
                for (a, b) in round(&tile.x, w) {
                    let lo = (a / 4, 0, z0 / 4);
                    let hi = (b.div_ceil(4), self.bricks.dims1.1, z1.div_ceil(4));
                    regions.push((lo, (hi.0 - lo.0, hi.1 - lo.1, hi.2 - lo.2)));
                }
            }
        }
        (regions.len() <= MAX_REGIONS).then_some(regions)
    }

    /// Rebuild the level-1 bricks of each region (origin, count in 4^3 bricks), then the
    /// level-2 bricks over them.
    fn patch(&mut self, gpu: &Gpu, regions: &[((u32, u32, u32), (u32, u32, u32))], terrain: TerrainChange<'_>) -> Result<Option<f64>> {
        if regions.is_empty() {
            return Ok(Some(0.0));
        }
        self.terrain_moved(terrain);
        let mut encoder = gpu.encoder("core bricks");
        let timing = self.brick_timing.begin(gpu, 2);
        if let Some(t) = &timing {
            t.stamp(&mut encoder, 0);
        }
        self.encode_patch(gpu, &mut encoder, regions);
        if let Some(t) = timing {
            t.stamp(&mut encoder, 1);
            self.brick_timing.finish(&mut encoder, t);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
        self.brick_timing.retire();
        gpu.check_alive()?;
        Ok(self.brick_timing.stamps().map(|t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        }))
    }

    /// Record the rebuild of each region's level-1 bricks, then the level-2 bricks over them,
    /// into `encoder` (the region table is written on the queue, so it lands before the
    /// encoder's next submission).
    fn encode_patch(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, regions: &[((u32, u32, u32), (u32, u32, u32))]) {
        // What follows the terrain is told by the callers ([`Self::terrain_moved`]).
        let (w, h, d) = self.world_size;
        let mut bytes = vec![0u8; REGION_STRIDE as usize * 2 * regions.len()];
        let put = |bytes: &mut [u8], slot: usize, origin: (u32, u32, u32), count: (u32, u32, u32)| {
            let at = slot * REGION_STRIDE as usize;
            for (i, v) in [origin.0, origin.1, origin.2, 0, count.0, count.1, count.2, 0, w, h, d, 0].iter().enumerate() {
                bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
            }
        };
        let n = regions.len();
        let mut level2 = Vec::with_capacity(n);
        for (i, &(o, c)) in regions.iter().enumerate() {
            put(&mut bytes, i, o, c);
            let o2 = (o.0 / 4, o.1 / 4, o.2 / 4);
            let e2 = ((o.0 + c.0).div_ceil(4), (o.1 + c.1).div_ceil(4), (o.2 + c.2).div_ceil(4));
            let c2 = (e2.0 - o2.0, e2.1 - o2.1, e2.2 - o2.2);
            put(&mut bytes, n + i, o2, c2);
            level2.push(c2);
        }
        gpu.queue.write_buffer(&self.region_buffer, 0, &bytes);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core bricks"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.level1);
            pass.set_bind_group(0, &self.bricks.build1, &[]);
            for (i, &(_, c)) in regions.iter().enumerate() {
                pass.set_bind_group(2, &self.region_group, &[(i as u64 * REGION_STRIDE) as u32]);
                pass.dispatch_workgroups(c.0.div_ceil(4), c.1.div_ceil(4), c.2.div_ceil(4));
            }
            pass.set_pipeline(&self.level2);
            pass.set_bind_group(1, &self.bricks.build2, &[]);
            for (i, c) in level2.iter().enumerate() {
                pass.set_bind_group(2, &self.region_group, &[((n + i) as u64 * REGION_STRIDE) as u32]);
                pass.dispatch_workgroups(c.0.div_ceil(4), c.1.div_ceil(4), c.2.div_ceil(4));
            }
        }
    }

    /// ASTRA D1 seam: the mesh primary's sample counts the record path takes as the adapter's
    /// offer (`None`: ask the adapter, the default), so a test can run a count this adapter
    /// offers as one it does not. Only narrows what is checked; the device still makes the
    /// attachments, so name only counts the adapter really offers.
    pub fn set_sample_offer(&mut self, counts: Option<&[u32]>) {
        self.set_sample_offer_mask(counts.map(|c| c.iter().filter(|&&n| n < 32).fold(0u32, |m, &n| m | 1 << n)));
    }

    fn set_sample_offer_mask(&mut self, mask: Option<u32>) {
        self.sample_offer = mask;
        if let Some(m) = self.mesh.as_mut() {
            m.sample_offer = mask;
        }
    }

    /// The meshes built (the first mesh frame: the volume read back and meshed), or brought
    /// up to what the volume holds since the bricks last changed.
    /// RF-SWITCH 4a: **the first meshes from whole meshes made off the presenter** (the render
    /// feed's pack; [`super::mesh_core::MeshCore::with_whole`]): nothing read back or meshed
    /// here. A core that has meshes stages them instead ([`Self::install_meshes`]).
    pub fn build_meshes_from(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, whole: super::mesh_core::WholeMeshes) -> Result<()> {
        ensure!(self.mesh.is_none(), "the core has meshes: stage whole meshes instead");
        let bricks = (&self.bricks.l1.view, &self.bricks.l2.view);
        self.mesh = Some(super::mesh_core::MeshCore::with_whole(gpu, renderer, bricks, &self.sky_cut, self.mesh_pipes.clone(), whole)?);
        if let Some(m) = &mut self.mesh { m.set_extra(gpu, &self.fine_sun.buffer); }
        if self.counting {
            self.mesh.as_mut().unwrap().set_counting(gpu, true);
        }
        self.set_sample_offer_mask(self.sample_offer);
        #[cfg(feature = "rtx")]
        {
            self.hw.rtx = None;
        }
        self.mesh_stale = MeshStale::Fresh;
        Ok(())
    }

    fn bring_meshes_up(&mut self, gpu: &Gpu, renderer: &VoxelRenderer) -> Result<()> {
        if self.mesh.is_none() {
            let bricks = (&self.bricks.l1.view, &self.bricks.l2.view);
            self.mesh = Some(super::mesh_core::MeshCore::with_pipelines(gpu, renderer, bricks, &self.sky_cut, self.mesh_pipes.clone())?);
            if let Some(m) = &mut self.mesh { m.set_extra(gpu, &self.fine_sun.buffer); }
            // FAR-512-TESTS: a mesh core made after counting was switched on counts too.
            if self.counting {
                self.mesh.as_mut().unwrap().set_counting(gpu, true);
            }
            self.set_sample_offer_mask(self.sample_offer);
            #[cfg(feature = "rtx")]
            {
                self.hw.rtx = None;
            }
            self.mesh_stale = MeshStale::Fresh;
            return Ok(());
        }
        let mesh = self.mesh.as_mut().unwrap();
        match std::mem::take(&mut self.mesh_stale) {
            MeshStale::Fresh => {}
            MeshStale::Tiles(tiles) => {
                mesh.update_tiles_here(gpu, &tiles)?;
            }
            MeshStale::All => {
                mesh.refresh(gpu)?;
            }
        }
        Ok(())
    }

    /// MESH-GLYPHS: the meshes built from, or brought up to, `cells` (the CPU-side cells the
    /// volume was uploaded from, its texture order: the sink's pack master), so the next mesh
    /// frame reads nothing back. What changed since the bricks last did ([`Self::update_tiles`]'s
    /// tiles, or everything after [`Self::rebuild_bricks`]) is classed afresh from `cells` and
    /// the chunks it touches remeshed. Returns that remesh (`None`: the meshes were built).
    /// **MODELS-WORLD: world cells the meshes draw as open** (the cells a building model stands
    /// in for: a hunter's rack's or a latrine's timber), from now on; the same list again does
    /// nothing. The volume, its light, its bricks and the march's shadows keep the cells; only
    /// the meshes of the chunks touching a changed cell are made again (queued). Nothing before
    /// the meshes exist, and meshes made afresh start with none: call it each frame, after the
    /// meshes are synced and before the frame is drawn.
    pub fn set_hidden_cells(&mut self, gpu: &Gpu, cells: &[[u32; 3]]) -> Result<()> {
        // MODELS-SHADOW: the ray primary's walk and the sun march leave them out too.
        self.fine_sun.set_hidden(cells);
        if let Some(mesh) = &mut self.mesh {
            mesh.set_hidden(gpu, cells)?;
        }
        Ok(())
    }

    pub fn sync_meshes(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, cells: &[crate::voxel::VoxelTexel]) -> Result<Option<super::mesh_core::Remesh>> {
        self.sync_meshes_with(gpu, renderer, cells, true)
    }

    /// Whether the next mesh sync reclasses the whole volume (measurement only).
    pub fn mesh_all_stale(&self) -> bool {
        matches!(self.mesh_stale, MeshStale::All) && self.mesh.is_some()
    }

    /// [`Self::sync_meshes`] on a frame's path (DIG-PATH, Astra's review D5): the remeshed
    /// chunks' vertex writes are queued, never waited on; the frame's own submission carries
    /// them ahead of the raster and the acceleration structure builds that read them. (A
    /// first build still waits: it allocates and fills the whole pool.)
    pub fn sync_meshes_queued(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, cells: &[crate::voxel::VoxelTexel]) -> Result<Option<super::mesh_core::Remesh>> {
        self.sync_meshes_with(gpu, renderer, cells, false)
    }

    fn sync_meshes_with(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, cells: &[crate::voxel::VoxelTexel], wait: bool) -> Result<Option<super::mesh_core::Remesh>> {
        let cells: &[[u8; 4]] = bytemuck::cast_slice(cells);
        if self.mesh.is_none() {
            let bricks = (&self.bricks.l1.view, &self.bricks.l2.view);
            self.mesh = Some(super::mesh_core::MeshCore::with_cells(gpu, renderer, bricks, &self.sky_cut, self.mesh_pipes.clone(), Some(cells))?);
            if let Some(m) = &mut self.mesh { m.set_extra(gpu, &self.fine_sun.buffer); }
            // FAR-512-TESTS: a mesh core made after counting was switched on counts too.
            if self.counting {
                self.mesh.as_mut().unwrap().set_counting(gpu, true);
            }
            self.set_sample_offer_mask(self.sample_offer);
            #[cfg(feature = "rtx")]
            {
                self.hw.rtx = None;
            }
            self.mesh_stale = MeshStale::Fresh;
            return Ok(None);
        }
        let mesh = self.mesh.as_mut().unwrap();
        let remesh = match std::mem::take(&mut self.mesh_stale) {
            MeshStale::Fresh => super::mesh_core::Remesh::default(),
            MeshStale::Tiles(tiles) if wait => mesh.sync(gpu, cells, Some(&tiles))?,
            MeshStale::Tiles(tiles) => mesh.sync_queued(gpu, cells, Some(&tiles))?,
            MeshStale::All if wait => mesh.sync(gpu, cells, None)?,
            MeshStale::All => mesh.sync_queued(gpu, cells, None)?,
        };
        Ok(Some(remesh))
    }

    /// WRAP-RENDER: whether this world wraps in z too (a torus). The free camera's laps of it
    /// are [`Self::laps`]'s.
    pub fn wrap_z(&self) -> bool {
        self.wrap_z
    }

    /// The world's size in voxels (x, y, z).
    pub fn world_dims(&self) -> (u32, u32, u32) {
        self.world_size
    }

    /// WRAP-RENDER: the copies of this world `view` meets ([`super::mesh_core::laps_2d`]: on a
    /// ring one row in x, on a torus both ways), widened by `margin` voxels: what the passes
    /// draw, for the app's picks and camera follow (WRAP-APP) to ask the same.
    pub fn laps(&self, view: &CoreView, margin: f32) -> super::mesh_core::Laps {
        let (w, h, d) = self.world_size;
        super::mesh_core::laps_2d(view, [w as f32, h as f32, d as f32], self.wrap_z, margin)
    }

    /// The meshes, once a mesh frame has built them ([`Primary::Mesh`]).
    pub fn meshes(&self) -> Option<&super::mesh_core::MeshCore> {
        self.mesh.as_ref()
    }

    /// Torus fade: clear through start * side horizontally from the eye, then the selected curve.
    /// Off disables all torus haze; rings ignore these settings.
    pub fn set_torus_haze(&mut self, enabled: bool, start_worlds: f32, ramp_worlds: f32, curve: f32) {
        self.torus_haze_enabled = enabled && start_worlds.is_finite() && start_worlds >= 0.0
            && ramp_worlds.is_finite() && ramp_worlds > 0.0
            && curve.is_finite() && curve > 0.0;
        self.torus_haze_start_worlds = start_worlds;
        self.torus_haze_ramp_worlds = ramp_worlds;
        self.torus_haze_curve = curve;
    }

    /// Study switch: retain the same haze while measuring the cost of unculled laps.
    pub fn set_cull_haze_laps(&mut self, on: bool) {
        self.cull_haze_laps = on;
    }

    /// The torus fade's start and full ground distances from the eye (voxels) under
    /// `horizon` (`CoreLook::horizon`); zeros on a ring (and with the torus haze off, under
    /// `Today`).
    pub fn torus_depths(&self, horizon: horizon::Horizon) -> (f32, f32) {
        let today = sky::torus_haze_depths(self.wrap_z, self.world_size, self.torus_haze_enabled,
            self.torus_haze_start_worlds, self.torus_haze_ramp_worlds);
        if !self.wrap_z {
            return today;
        }
        horizon.haze_depths(today)
    }

    /// HORIZON's bend under `horizon`, measured from the ground point `at` (x, z: the
    /// camera's focus, `CoreView::bend`'s): a torus only (flat on a ring).
    pub fn bend(&self, horizon: horizon::Horizon, at: [f32; 2]) -> horizon::Bend {
        if self.wrap_z {
            horizon.bend(at)
        } else {
            horizon::Bend { at, ..horizon::Bend::default() }
        }
    }

    /// PIC-COST: `view` as a frame under `look` draws with it: its haze's lap cut (the full
    /// haze's distance, when the haze and the sky are on) and HORIZON's bend measured from
    /// `view.bend.at`. What the presenter culls the animals it poses by.
    pub fn drawn_view(&self, view: &CoreView, look: &CoreLook) -> CoreView {
        let full_haze = if look.haze && self.sky_look.on { self.torus_depths(look.horizon).1 } else { 0.0 };
        CoreView {
            haze_full: haze_cull_depth(*look, self.cull_haze_laps, full_haze),
            bend: self.bend(look.horizon, view.bend.at),
            ..*view
        }
    }

    fn haze_full(&self, look: &CoreLook) -> f32 {
        self.torus_depths(look.horizon).1
    }

    /// VIEW-DISTANCE: how far from the eye the clouds are drawn over the sky, ground voxels:
    /// the land's full haze distance under `look.horizon` (`light.horizon_distance_m`; under
    /// `today` that mode's torus haze), the same on any map. No margin past it: the layer's
    /// points are faded by their own ground distance as the land is (the far half of it), so
    /// cloud and land are gone at the same distance (on World 5 this is 768 voxels, main's 1.5
    /// map widths, which Wrysk set on 2026-12-07). 0 (no limit) on a ring or with no haze.
    pub fn cloud_reach(&self, look: &CoreLook) -> f32 {
        self.haze_full(look)
    }

    /// Terrain lap pairs in view before and after full-haze culling (CPU only).
    pub fn haze_lap_counts(&self, view: &CoreView, look: CoreLook, _size: (u32, u32)) -> (usize, usize) {
        let (w, h, d) = self.world_size;
        let dims = [w as f32, h as f32, d as f32];
        let bare = CoreView {
            haze_full: 0.0,
            ..*view
        };
        let culled = CoreView {
            haze_full: haze_cull_depth(look, self.cull_haze_laps && self.sky_look.on, self.haze_full(&look)),
            ..bare
        };
        let laps = self.laps(&bare, 0.0);
        (
            laps.in_view(&bare, dims, 0.0).count(),
            laps.in_view(&culled, dims, 0.0).count(),
        )
    }

    /// The slicer's per-cell sky fan ([`skycut`]): shared with any other primary drawing this
    /// world over these bricks, and its switch to the per-pixel reference.
    pub fn sky_cut(&self) -> &skycut::SkyCut {
        &self.sky_cut
    }

    /// The mesh primary's pipelines (what the hardware sun's are compiled for:
    /// [`super::mesh_core::rtx::RtxPipelines::build`]).
    pub fn mesh_pipelines(&self) -> &super::mesh_core::MeshPipelines {
        &self.mesh_pipes
    }

    /// RTX-APP: draw [`SunPath::Hardware`] frames with these hardware sun pipelines (compiled
    /// ahead for this core's mesh pipelines on this device) from the next mesh frame on.
    #[cfg(feature = "rtx")]
    pub fn set_hardware_sun(&mut self, gpu: &Gpu, pipes: super::mesh_core::rtx::RtxPipelines) -> Result<()> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries");
        ensure!(pipes.fits(gpu, &self.mesh_pipes), "these hardware sun pipelines were built for another device or mesh pipelines");
        // WARM-KEY: structures already made draw with the new set (more modes, compiled since;
        // WARM-KEY-FIX: from the next frame, its shade and water passes taken again).
        if let Some(rtx) = self.hw.rtx.as_mut() {
            rtx.set_pipelines(gpu, pipes.clone())?;
        }
        self.hw.pipes = Some(pipes);
        Ok(())
    }

    /// **The hardware sun mode a frame of `look` would trace in but whose pipelines are not
    /// here** (WARM-KEY): `None` when they are, or when `look` traces nothing. Until they are
    /// handed in ([`Self::set_hardware_sun`], compiled off the frame path) the sun is marched.
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_missing(&self, look: &CoreLook) -> Option<super::mesh_core::rtx::RtxMode> {
        // STEP4-MEASURE: the timing-only terrain sun's modes the core adds to a set here on
        // their first frame ([`Self::hardware_sun_frame`]); with none here they are missing.
        let mode = look.hardware_sun_mode().filter(|m| m.sun != super::mesh_core::rtx::MeshSun::HardwareTerrain || self.hw.pipes.is_none())?;
        (!self.hw.pipes.as_ref().is_some_and(|p| p.has_for_water(mode, look.water_passes()))).then_some(mode)
    }

    /// WARM-KEY: the terrain quads a frame of the hardware sun's first build makes from the next
    /// build on (0: all in one frame, as before; the default
    /// [`super::mesh_core::rtx::FIRST_BUILD_QUADS`]).
    #[cfg(feature = "rtx")]
    pub fn set_hardware_sun_first_build(&mut self, quads: u64) {
        self.hw.first_quads = Some(quads);
    }

    /// FAR-512: whether the plants' sun is traced in hardware where the terrain's is (on by
    /// default: the march's answer, as the terrain's); off marches it, as before.
    #[cfg(feature = "rtx")]
    pub fn set_plant_hardware_sun(&mut self, on: bool) {
        self.hw.plants_off = !on;
    }

    /// Whether the hardware sun's pipelines are here ([`Self::set_hardware_sun`]).
    pub fn hardware_sun_ready(&self) -> bool {
        #[cfg(feature = "rtx")]
        return self.hw.pipes.is_some();
        #[cfg(not(feature = "rtx"))]
        false
    }

    /// Whether the last mesh frame traced its sun in hardware.
    pub fn hardware_sun_drawn(&self) -> bool {
        #[cfg(feature = "rtx")]
        return self.hw.drawn;
        #[cfg(not(feature = "rtx"))]
        false
    }

    /// The most recent hardware frame's acceleration-structure sync (built is false when
    /// unchanged). Its GPU time is the previous timed build's on the frame path.
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_build(&self) -> Option<super::mesh_core::rtx::RtxBuild> {
        self.hw.last
    }

    /// TRACED-PACE: the CPU time of the last mesh frame's hardware sun step, ms.
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_frame_ms(&self) -> f64 {
        self.hw.frame_ms
    }

    /// The acceleration structures brought up to the meshes now (after
    /// [`Self::sync_meshes`]), waited on and timed: a measurement of what a frame's sync
    /// costs. `None` before a frame drew with the hardware sun.
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_sync(&mut self, gpu: &Gpu) -> Result<Option<super::mesh_core::rtx::RtxBuild>> {
        let (Some(rtx), Some(mesh)) = (self.hw.rtx.as_mut(), self.mesh.as_mut()) else {
            return Ok(None);
        };
        let b = rtx.sync(gpu, mesh)?;
        self.hw.remember_build(b);
        Ok(Some(b))
    }

    /// Drop the acceleration structures: the next hardware sun frame builds them afresh from
    /// the meshes (a check that a frame's syncs come to a fresh build).
    #[cfg(feature = "rtx")]
    pub fn reset_hardware_sun(&mut self) {
        self.life.release_hw_images();
        if self.hw.rtx.take().is_some()
            && let Some(mesh) = self.mesh.as_mut()
        {
            super::mesh_core::rtx::MeshRtx::detach(mesh);
        }
    }

    /// The hardware sun for this mesh frame: the acceleration structures built (the first
    /// frames, WARM-KEY: a budget a frame, the march until they are whole) or brought up to
    /// the chunks remeshed since, and the shade passes swapped; or, where `look`'s sun is the
    /// march, the device has no ray queries or the pipelines for its mode are not here yet,
    /// the march (and the structures dropped).
    #[cfg(feature = "rtx")]
    fn hardware_sun_frame(&mut self, gpu: &Gpu, look: &CoreLook, reflect_cells: u32) -> Result<()> {
        use super::mesh_core::rtx::{MeshRtx, Tracing};
        let mode = look.hardware_sun_mode();
        // STEP4-MEASURE: the timing-only terrain sun's modes compile on the first frame that
        // asks, on the frame path, into the set here (the app never asks; with no set here
        // the host is told they are missing, as any mode's, [`Self::hardware_sun_missing`]).
        if let Some(m) = mode.filter(|m| m.sun == super::mesh_core::rtx::MeshSun::HardwareTerrain)
            && gpu.ray_queries()
            && self.mesh.is_some()
            && let Some(p) = self.hw.pipes.as_ref().filter(|p| !p.has_for_water(m, look.water_passes()))
        {
            let grown = p.with_modes(gpu, &[m])?;
            self.set_hardware_sun(gpu, grown)?;
        }
        let Some(mesh) = self.mesh.as_mut() else { return Ok(()) };
        let pipes = self.hw.pipes.as_ref().filter(|p| gpu.ray_queries() && mode.is_some_and(|m| p.has_for_water(m, look.water_passes())));
        let Some(pipes) = pipes else {
            if self.hw.rtx.take().is_some() {
                self.life.release_hw_images();
                MeshRtx::detach(mesh);
            }
            self.hw.drawn = false;
            return Ok(());
        };
        // TRACED-PACE: the structures hold what this frame's passes trace: the stop faces only
        // where a pass queries them, lap copies only within the longest ray (the sun's, or the
        // water's mirror ray where that is longer).
        let sun = mode.map_or(super::mesh_core::rtx::MeshSun::Hardware, |m| m.sun);
        let plants = !self.hw.plants_off && pipes.plant_shade().is_some();
        let tracing = Tracing {
            stops: super::mesh_core::rtx::stops_traced(sun, plants, pipes.plants_feed_life()),
            reach: super::mesh_core::rtx::REACH.max(reflect_cells as f32),
        };
        let built = match self.hw.rtx.as_mut() {
            None => {
                let quads = self.hw.first_quads.unwrap_or(super::mesh_core::rtx::FIRST_BUILD_QUADS);
                let (rtx, built) = MeshRtx::with_pipelines_budgeted(gpu, mesh, pipes.clone(), quads, tracing)?;
                self.hw.rtx = Some(rtx);
                built
            }
            Some(rtx) => {
                rtx.set_tracing(mesh, tracing);
                rtx.sync_frame(gpu, mesh)?
            }
        };
        self.hw.remember_build(built);
        // WARM-KEY: traced only against whole structures; the march until then. WARM-KEY-FIX:
        // drawn says whether this frame's sample count has its traced passes in use.
        self.hw.drawn = false;
        if let (Some(rtx), Some(mode)) = (self.hw.rtx.as_ref().filter(|r| r.complete()), mode) {
            self.hw.drawn = rtx.shade(mesh, mode);
        }
        Ok(())
    }

    /// The water's quads the last build wrote, and the room it has (a read-back: captures).
    pub fn water_quads(&self, gpu: &Gpu) -> Result<(u32, u32)> {
        self.water_layer.quads(gpu)
    }

    /// Every water quad the chunks' draws take, what the builds counted and whether any face
    /// found no room (a read-back: tests).
    pub fn water_stored(&self, gpu: &Gpu) -> Result<super::mesh_core::water::WaterStored> {
        self.water_layer.stored(gpu)
    }

    /// The water chunks (16 x 16 columns each) the last frame's build rebuilt.
    pub fn water_built_chunks(&self) -> u32 {
        self.water_layer.last_built()
    }

    /// What the sky passes draw from the next frame on ([`sky`]).
    pub fn set_sky(&mut self, look: SkyLook) {
        self.sky_look = look;
    }

    /// CLOUD-VOXELS: the stored cloud cells, and what their pass did last frame.
    pub fn cloud_cells(&self) -> (&cloud_cells::CloudCells, cloud_layer::CloudStats) {
        (self.cloud_layer.cells(), self.cloud_layer.stats)
    }

    pub fn sky_look(&self) -> SkyLook {
        self.sky_look
    }

    /// WATER-FAR-3, diagnostics only: the floors the mesh lends the water capped at `bytes`
    /// from the next frame (0: the device's limit), as on a device whose storage binding is
    /// that small.
    #[doc(hidden)]
    pub fn set_water_floor_room_cap(&mut self, bytes: u64) {
        self.floor_room_cap = bytes;
    }

    /// RC-LOD: the mesh primary's far-zoom shading cap from the next frame on
    /// ([`super::mesh_core::ShadeCap`]; `ShadeCap::OFF` shades every texel).
    pub fn set_shade_cap(&mut self, cap: super::mesh_core::ShadeCap) {
        self.shade_cap_pinned = Some(cap);
    }

    /// Resume the configured terrain budget and resolution scaling after an explicit cap.
    pub fn use_configured_shade_cap(&mut self) {
        self.shade_cap_pinned = None;
    }

    /// ONE-LIGHT-4: draw one light from `anchor` from the next frame on, whatever the
    /// renderer's `[light] one_light_anchor` says (`None`: the configured one again). For
    /// comparisons drawn in one process, both anchors at the same frozen moment.
    pub fn set_one_light_anchor(&mut self, anchor: Option<crate::voxel::OneLightAnchor>) {
        self.one_light_anchor = anchor;
    }

    /// CAP-4K: the effective far-zoom shading cap for a frame `height` pixels tall: scales the
    /// 1080p base `under_px` and `plants_under_px` by `height / 1080`, unless a caller pinned
    /// raw target-pixel thresholds via [`Self::set_shade_cap`].
    pub fn effective_shade_cap(&self, height: u32) -> super::mesh_core::ShadeCap {
        self.shade_cap_pinned.unwrap_or_else(|| self.shade_cap.for_height(height))
    }

    /// WATER-FAR: on the mesh primary, the water's floors from the mesh's extra pass (the
    /// colours it took for its listed pixels' texels) in place of shading them again: in the
    /// water's extra pass (`extra`: the same colours, the same picture) and in its every-pixel
    /// shade (`shade`: a pixel whose floor no mesh pass shaded nearby is then no longer listed
    /// for that alone). Both on by default (WATER-FAR-2): every listed pixel has room for its
    /// floors (its entry is its place in the mesh's list), so which pixels take them does not
    /// hang on the order the GPU ran the mesh's threads, and a pixel the levers keep in the
    /// shade walks each of its entries' water as the extra pass did.
    pub fn set_water_floors(&mut self, extra: bool, shade: bool) {
        self.water_far = (self.water_far & !3) | u32::from(extra) | (u32::from(shade) << 1);
    }

    /// WATER-FAR: the water's every-pixel shade works a pixel's third and fourth entry
    /// texels' terms itself where they found no slot (on, the default), rather than listing
    /// the pixel for the extra pass (off, as before). Such a pixel walks each entry's water
    /// itself (WATER-FAR-2), as the extra pass does; its mirrors are the shade's.
    /// FREE-WATER's W-TILES (on by default; `CUBARIUM_WATER_TILES=0` off): the water's shade
    /// runs only over the 16 x 8 tiles holding a water sample, the others written dry by a
    /// light pass. The same picture either way.
    pub fn set_water_tiles(&mut self, on: bool) {
        self.water_layer.set_tiles(on);
    }

    pub fn set_water_own_terms(&mut self, on: bool) {
        self.water_far = (self.water_far & !4) | (u32::from(on) << 2);
    }

    /// WATER-FAR study (off by default): the water's every-pixel shade takes, for a floor
    /// texel the mesh's far-zoom cap borrowed a colour for, that borrowed colour (as the dry
    /// terrain shows it), rather than listing the pixel for the extra pass to shade it in full.
    pub fn set_water_borrowed_floors(&mut self, on: bool) {
        self.water_far = (self.water_far & !8) | (u32::from(on) << 3);
    }

    /// WATER-EXTRA, timing probes only (all off by default; on, the water's listed pixels are
    /// drawn wrong): the water's extra pass returns at once (`empty`), skips its mirror rays
    /// (`no_mirror`) or shades no floor texel in full (`no_floor`), so timings apportion its
    /// time. From the next frame.
    #[doc(hidden)]
    pub fn set_water_extra_probe(&mut self, empty: bool, no_mirror: bool, no_floor: bool) {
        self.water_far = (self.water_far & !0x70) | (u32::from(empty) << 4) | (u32::from(no_mirror) << 5) | (u32::from(no_floor) << 6);
    }

    /// WATER-FAR: draw the water's chunks only on the laps where they are in view (on, the
    /// default), or every chunk on every lap in view (off, as before). The same picture.
    pub fn set_cull_water_chunks(&mut self, on: bool) {
        self.water_layer.set_cull_chunks(on);
    }

    /// Count work from the next frame for [`RenderCore::work_counts`]. The first
    /// counted animal draw on each sun path can compile its diagnostic pipeline.
    pub fn set_counting(&mut self, gpu: &Gpu, on: bool) {
        self.counting = on;
        if let Some(m) = self.mesh.as_mut() {
            m.set_counting(gpu, on);
        }
        self.life.set_counting(gpu, on);
        self.water_layer.set_counting(gpu, on);
        // TRI-WHY: the fine lists' census (its pipelines made the first time it is asked).
        if let Some(f) = self.fine.as_mut()
            && let Err(e) = f.set_census(gpu, on && self.census_counts)
        {
            eprintln!("cubarium render core: the fine census is unavailable: {e:#}");
        }
    }

    /// TRI-WHY: **whether a counted frame also takes the fine lists' census** (on unless told).
    /// A census picture makes its fine list afresh, and with the list made on the lister thread
    /// the whole census comes a picture later, so a count that did not ask for one goes without:
    /// its one counted frame is then drawn from the lists a frame nobody counted draws. Read
    /// by the next [`Self::set_counting`].
    pub fn set_census_counts(&mut self, on: bool) {
        self.census_counts = on;
    }

    /// CULL-SIZE: the fine oracle on or off for the pass now made (a test's switch; a probe's
    /// is `CUBARIUM_FINE_ORACLE=1`, read once).
    #[cfg(test)]
    pub(crate) fn set_fine_oracle(&mut self, on: bool) {
        if let Some(f) = self.fine.as_mut() {
            f.set_oracle(on);
        }
    }

    /// FAR-512: the last frame's work counts, with counting on ([`RenderCore::set_counting`]);
    /// waits on the GPU. Counters of a pass the frame did not draw keep their last values.
    pub fn work_counts(&self, gpu: &Gpu) -> Result<WorkCounts> {
        let m = match &self.mesh {
            Some(mesh) => mesh.work_counts(gpu)?,
            None => [0; super::work_count::WorkCounter::SLOTS],
        };
        let p = self.life.work_counts(gpu)?;
        let far = match &self.life.far { Some(f) if f.counting && f.drew => f.counts(gpu)?, _ => [0; 8] };
        let laps = self.mesh.as_ref().map_or((0, 0), |m| m.last_laps);
        let mut life = self.life.last_draws;
        let plant_stats = self.life.vis_stats(gpu)?;
        life.plant_cells += p[12];
        // Beyond the 16 captured laps the fallback draws all cells. A draw probe can
        // keep every lap in the cull while submitting no cells at all.
        let fed = p[16..32].iter().copied().map(u64::from).sum::<u64>()
            + u64::from(life.plant_laps.min(life.plant_draws).saturating_sub(16)) * u64::from(p[12]);
        let temporal_reads = match self.temporal.as_ref().and_then(|t| t.counts()) {
            Some(counts) if counts.on() => {
                let c = counts.read(gpu)?;
                [c[0], c[1], c[2], c[3], c[4], c[5]]
            }
            _ => [0; 6],
        };
        let image_aa_reads = match &self.image_aa {
            Some(f) if f.counts.on() => {
                let c = f.counts.read(gpu)?;
                std::array::from_fn(|i| c[i])
            }
            _ => [0; 8],
        };
        life.plant_instances += fed;
        life.plant_vertices += fed * u64::from(p[life::PLANT_VERTICES_SLOT]);
        Ok(WorkCounts {
            temporal_reads,
            image_aa_reads,
            scene_draws: self.scene_draws,
            main: m[0],
            listed: m[1],
            shade_suns: m[2],
            main_stamped: m[3],
            other: m[4],
            reused: m[5],
            capped_px: m[6],
            borrowed: m[7],
            fallback: m[8],
            shaded: m[9],
            probes: m[10],
            probes_lost: m[11],
            extra_suns: m[12],
            other_stamped: m[13],
            probes_reused: m[14],
            jobs: m[15],
            group_reads: m[16],
            representative_reads: m[17],
            listed_texels: m[18],
            one_light_pixels: m[19],
            one_light_blend: m[20],
            one_light_mixed: m[21],
            vine_pixels: m[22], fine_vine_pixels: m[30],
            vine_walks: m[27],
            vine_compacted_pixels: m[28],
            vine_dispatches: m[29],
            vine_steps: m[23],
            vine_walk_reads: m[24],
            terrain_map_reads: m[25],
            terrain_sun_steps: m[26],
            figure_vine_walks: p[39],
            figure_vine_steps: p[40],
            figure_vine_reads: p[41],
            figure_vine_requests: p[42],
            plant_frags: p[0],
            plant_census_cells: p[life::PLANT_CELL_CENSUS_SLOT..56].try_into().unwrap(),
            plant_census_fragments: p[60..72].try_into().unwrap(),
            plant_certified_fragments: p[56],
            plant_statistics: plant_stats.as_ref().map(|s| [s.vertices, s.primitives_in, s.primitives_out, s.fragments]),
            plant_neighbour_frags: p[8],
            plant_hole_free_frags: p[13],
            plant_terrain_frags: p[9],
            plant_depth_writes: p[10],
            plant_write_limit_samples: p[11],
            plant_written: p[1],
            plant_pixels: p[2],
            plant_samples: p[3],
            plant_hidden: p[4],
            plant_texels: p[5],
            plant_suns: p[6],
            plant_shown: p[7],
            far_blocks: far[0],
            far_overflow: far[1],
            far_blocks_by_px: [far[2], far[3], far[4], far[5]],
            far_voxels: far[6],
            far_frags: p[57],
            far_written: p[58],
            far_filled: p[59],
            plant_instances_by_lap: p[16..32].try_into().expect("16 lap slots"),
            plant_jobs_listed: p[32],
            plant_job_suns: p[33],
            plant_self_lit: p[34],
            plant_stats,
            figure_frags: p[life::FIGURE_FRAGS_SLOT],
            figure_suns: p[life::FIGURE_FRAGS_SLOT + 1],
            figure_cube_suns: p[life::FIGURE_FRAGS_SLOT + 2],
            figure_stats: self.life.fig_stats(gpu)?,
            fine: self.fine_stats(),
            fine_census: match &self.fine { Some(f) => f.census(gpu)?, None => None },
            mesh_laps: laps.0,
            glyph_laps: laps.1,
            life,
            hardware_sun: self.hardware_sun_drawn(),
            water: if self.drew_water { self.water_layer.work_counts(gpu)? } else { Default::default() },
        })
    }

    /// FAR-512: split the mesh primary's extra pass (plan, a texel a thread, resolve: the same
    /// picture; on by default) or draw it as one pass, as before.
    pub fn set_split_extra(&mut self, on: bool) {
        self.split_extra = on;
    }

    /// FIX-R4: a debug switch for A/B counts and timing. On, the mesh primary's capped extra
    /// pass casts a probed texel's sun again in its full shade, as before FIX-R4; off (the
    /// default), the full shade takes the probe's answer. The same picture.
    pub fn set_recast_probes(&mut self, on: bool) {
        self.recast_probes = on;
    }

    /// Compare the same loaded scene with an original vine shader path.
    #[doc(hidden)]
    pub fn set_vine_depth_reference(&mut self, reference: Option<VineDepthReference>) {
        self.vine_depth_reference = reference;
    }

    /// FAR-512: draw each animal tile only on the laps where it can be in view (on by
    /// default: the same picture), or on every lap the view sees, as before.
    pub fn set_cull_figure_laps(&mut self, on: bool) {
        self.life.cull_figure_laps = on;
    }

    /// VRAM-LAYER-A: draw layer A full screen for reference comparisons (default off).
    pub fn set_full_layer_a(&mut self, on: bool) {
        self.life.full_layer_a = on;
    }

    /// Layer A's screen origin, allocation size and bytes after the last life frame.
    pub fn layer_a(&self) -> Option<((u32, u32), (u32, u32), u64)> {
        self.life.layer_a()
    }

    /// LAYER-B-RECT: draw the animals' cross-fades into the full-screen layer B, as before
    /// (the same picture; off by default: B covers only the cross-fading figures' rect).
    pub fn set_full_layer_b(&mut self, on: bool) {
        self.life.full_layer_b = on;
    }

    /// LAYER-B-RECT: the animals' layer B after the last frame: the screen pixel its texel
    /// (0, 0) stood for, its size and its bytes (`None` before the first frame with life).
    pub fn layer_b(&self) -> Option<((u32, u32), (u32, u32), u64)> {
        self.life.layer_b()
    }

    /// Draw `scene`'s fine models with the animals using the warmed pipelines.
    /// `None` turns the fine pass off.
    pub fn set_fine(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, scene: Option<FineScene>) -> Result<()> {
        self.fine = if let Some(scene) = scene {
            ensure!(self.fine_pipes.fits(renderer), "the fine pipelines were built for another world layout or effect set");
            let mut f = fine::FinePass::new(gpu, &self.fine_pipes, scene)?;
            f.set_helpers(self.fine_helpers.clone());
            if self.counting
                && self.census_counts
                && let Err(e) = f.set_census(gpu, true)
            {
                eprintln!("cubarium render core: the fine census is unavailable: {e:#}");
            }
            Some(f)
        } else {
            None
        };
        self.life.release_fine_cull();
        Ok(())
    }

    /// FINE-MOVE: **the presenter's helper threads** (the app's `[figures] pose_threads` pool,
    /// on the presenter's own CPUs) the fine pass walks its cover bricks on; `None`: the
    /// calling thread alone. What is drawn is the same either way.
    pub fn set_helpers(&mut self, pool: Option<std::sync::Arc<rayon::ThreadPool>>) {
        if let Some(f) = &mut self.fine {
            f.set_helpers(pool.clone());
        }
        self.fine_helpers = pool;
    }

    /// MODELS-WORLD: the fine pass's models replaced by `models` (uploaded afresh; the pipeline,
    /// the instances and every key's level and fades kept). Nothing without a fine pass.
    pub fn set_fine_models(&mut self, gpu: &Gpu, models: Vec<crate::fine::Model>) -> Result<()> {
        match &mut self.fine {
            Some(f) => f.set_models(gpu, models),
            None => Ok(()),
        }
    }

    /// COVER-WIRE: [`Self::set_fine_models`] with `room` bytes of faces to spare for
    /// [`Self::put_fine_model`].
    pub fn set_fine_models_with_room(&mut self, gpu: &Gpu, models: Vec<crate::fine::Model>, room: u64) -> Result<()> {
        match &mut self.fine {
            Some(f) => f.set_models_with_room(gpu, models, room),
            None => Ok(()),
        }
    }

    /// COVER-WIRE: fine model `index` replaced (or, at the count, added) in place, only its
    /// own bytes uploaded (`fine::FinePass::put_model`). `false`: it did not fit; set the
    /// whole list again. Nothing without a fine pass.
    pub fn put_fine_model(&mut self, gpu: &Gpu, index: usize, model: crate::fine::Model) -> Result<bool> {
        match &mut self.fine {
            Some(f) => f.put_model(gpu, index, model),
            None => Ok(false),
        }
    }

    /// DRONE-THIRD: palette rows `first..` of fine model `index` set to `colours` in place
    /// (`fine::FinePass::put_colours`: the drone's face). `false`: no fine pass, no such model,
    /// or past its palette.
    pub fn put_fine_colours(&mut self, gpu: &Gpu, index: usize, first: usize, colours: &[crate::fine::Colour]) -> bool {
        self.fine.as_mut().is_some_and(|f| f.put_colours(gpu, index, first, colours))
    }

    /// The fine pass's models (`None`: no fine pass).
    pub fn fine_models(&self) -> Option<&[crate::fine::Model]> {
        self.fine.as_ref().map(|f| f.models())
    }

    /// FINE-ASIDE: how many models the fine pass holds, or will once the puts asked are made
    /// (`None`: no fine pass).
    pub fn fine_model_count(&self) -> Option<usize> {
        self.fine.as_ref().map(|f| f.model_count())
    }

    /// **FINE-ASIDE: the fine pass's static list (plants, cover bricks, buildings) made on
    /// `link`'s lister** from now on, or (`None`) on this thread again. Nothing without a pass.
    pub fn set_fine_link(&mut self, gpu: &Gpu, link: Option<Box<dyn fine::aside::FineLink>>) {
        if let Some(f) = &mut self.fine {
            f.set_link(gpu, link);
        }
    }

    /// FINE-ASIDE: whether the fine pass's static list is made aside.
    pub fn fine_aside_on(&self) -> bool {
        self.fine.as_ref().is_some_and(|f| f.aside_on())
    }

    /// FINE-ASIDE: the last picture's static list meter (`None`: made on this thread).
    pub fn fine_aside_meter(&self) -> Option<fine::aside::AsideMeter> {
        self.fine.as_ref().and_then(|f| f.aside_meter())
    }

    /// FINE-ASIDE: the lister failed and took the static books with it (turn the pass off).
    pub fn fine_aside_failed(&self) -> Option<fine::aside::LinkFault> {
        self.fine.as_ref().and_then(|f| f.aside_failed())
    }

    /// FINE-ASIDE: the model puts asked ([`Self::put_fine_model`]) that found no room.
    pub fn take_fine_put_failures(&mut self) -> Vec<usize> {
        self.fine.as_mut().map(|f| f.take_put_failures()).unwrap_or_default()
    }

    /// The fine pass's instances and look as last set (`None`: no fine pass). LOOK-GRASS: a
    /// specimen adds its own instances to the app's and puts them back.
    pub fn fine_instances(&self) -> Option<(&[FineInstance], crate::fine::LodLook)> {
        self.fine.as_ref().map(|f| f.instances())
    }

    /// MODELS-SHADOW: whether fine plants cast into the fine sun map too (off by default: the
    /// plant's cells in the volume cast its shadow, as before).
    pub fn set_fine_shadow_plants(&mut self, on: bool) {
        if let Some(f) = &mut self.fine {
            f.set_shadow_plants(on);
        }
    }

    /// MODELS-SHADOW: whether the fine models cast into the sun map (on by default; off, a
    /// capture's A/B, draws no map and reads none).
    pub fn set_fine_shadows(&mut self, on: bool) {
        if let Some(f) = &mut self.fine {
            f.set_shadows(on);
        }
    }

    /// MODELS-SHADOW: the device bytes of the fine sun map and its buffer.
    pub fn fine_sun_bytes(&self) -> u64 {
        self.fine_sun.bytes()
    }

    /// MODELS-SHADOW: the cells the ray primary and the sun take as open (texture-order
    /// indices, `(z * height + y) * width + x`, ascending).
    pub fn hidden_cells(&self) -> &[u32] {
        self.fine_sun.hidden()
    }

    /// MODELS-WORLD: seconds a [`FinePlace::Building`] eases in over when first seen.
    pub fn set_fine_appear(&mut self, seconds: f32) {
        if let Some(f) = &mut self.fine {
            f.set_appear(seconds);
        }
    }

    /// FINE-PLANTS: how a grown plant's voxels change ([`fine::FinePlace::Grown`]).
    pub fn set_fine_plant_timing(&mut self, timing: fine::PlantTiming) {
        if let Some(f) = &mut self.fine {
            f.set_plant_timing(timing);
        }
    }

    /// FINE-VOXEL trial: the instances (and their look, or one level for all) the next frames
    /// draw; each key keeps its level and fade.
    pub fn set_fine_instances(&mut self, instances: Vec<FineInstance>, look: crate::fine::LodLook, level: Option<u8>) {
        if let Some(f) = &mut self.fine {
            f.set_instances(instances, look, level);
        }
    }

    /// FINE-RIG Arm SKIN: the skinning rows (model frame, world voxels) the posed fine
    /// instances name the next frames (`FinePlace::Posed`).
    pub fn set_fine_poses(&mut self, rows: Vec<[[f32; 4]; 3]>) {
        if let Some(f) = &mut self.fine {
            f.set_poses(rows);
        }
    }

    /// FINE-RIG: how the fine pass's rig instances draw ([`FineScene::live`]): SKIN's bending
    /// voxels (the default) or LIVE's posed mesh voxelised each frame; each instance in view
    /// cross-fades to it over the levels' fade. Nothing changes without a rig.
    pub fn set_fine_style(&mut self, style: crate::fine::FineStyle) {
        if let Some(f) = &mut self.fine {
            f.set_style(style);
        }
    }

    /// LIVE-WARM-2: hand the fine pass LIVE's arm made off the frame path ([`LiveArm`]), or
    /// `None` while it is made (or not yet asked for); from the first call on, a switch to LIVE
    /// keeps drawing SKIN until it is here, then cross-fades (never a frame waiting on a
    /// compile or a build). Nothing without a fine pass.
    pub fn set_fine_live_arm(&mut self, arm: Option<LiveArm>) {
        if let Some(f) = &mut self.fine {
            f.set_live_arm(arm);
        }
    }

    /// LIVE-WARM-2: whether the fine pass has a rig and no LIVE arm yet.
    pub fn fine_wants_live_arm(&self) -> bool {
        self.fine.as_ref().is_some_and(|f| f.wants_live_arm())
    }

    /// The style the fine pass's rig instances are asked to draw in ([`Self::set_fine_style`]).
    pub fn fine_style(&self) -> Option<crate::fine::FineStyle> {
        self.fine.as_ref().map(|f| f.style())
    }

    /// VINE-PREP: the last record's CPU clock at each of its [`STAMPS`] stamps (microseconds
    /// from its start; 0 where a stamp was not reached): the CPU each pass's recording took,
    /// as [`CoreTimes`] maps the GPU's stamps to passes.
    pub fn record_cpu_us(&self) -> [u32; STAMPS as usize] {
        self.record_cpu_us
    }

    /// FINISH-ASIDE: **record the next picture in parts.** From now until [`Self::end_cut`],
    /// at each of [`CUT_AT`]'s stamps the encoder recorded so far is handed to `aside` to
    /// finish and recording goes on in a fresh one labelled `label` (the caller's encoder is
    /// that fresh one afterwards: the picture's last part).
    pub fn begin_cut(&mut self, aside: &super::finish_aside::FinishAside, label: &'static str) {
        self.cut = Some(std::sync::Arc::new(Cut { aside: aside.clone(), label, parts: std::sync::Mutex::new(Vec::new()) }));
    }

    /// FINISH-ASIDE: the parts handed aside since [`Self::begin_cut`], in recording order (to
    /// be submitted, in that order, ahead of the last part); recording whole again.
    pub fn end_cut(&mut self) -> Vec<super::finish_aside::Finishing> {
        self.cut.take().map(|c| std::mem::take(&mut *c.parts.lock().unwrap_or_else(std::sync::PoisonError::into_inner))).unwrap_or_default()
    }

    /// PRES-PROF: the last record's CPU microseconds planning the animal layers.
    pub fn figure_plan_us(&self) -> u32 {
        self.figure_plan_us
    }

    /// LIVE-WARM-2: the fine pass's CPU wall of its last frame (`None` without a fine pass).
    pub fn fine_cpu(&self) -> Option<FineCpu> {
        self.fine.as_ref().map(|f| f.cpu)
    }

    /// FINE-RIG Arm LIVE: its last frame's jobs, room and GPU times (`None` until it is built).
    pub fn fine_live_stats(&self) -> Option<LiveStats> {
        self.fine.as_ref().and_then(|f| f.live_stats())
    }

    /// FINE-RIG Arm LIVE: the device's counts of its last frame (waits; a capture's or test's).
    pub fn fine_live_counts(&self, gpu: &Gpu) -> Result<Option<LiveCounts>> {
        self.fine.as_ref().map_or(Ok(None), |f| f.live_counts(gpu))
    }

    /// Device bytes of the fine pass's buffers, including both sets of draw records.
    pub fn fine_buffer_bytes(&self) -> Option<u64> {
        self.fine.as_ref().map(|f| f.buffer_bytes() + self.life.fine_cull_bytes())
    }

    /// RESOLVE-LEVELS: the frame clock the last [`Self::set_fine_clock`] gave (diagnostics).
    pub fn fine_clock(&self) -> f64 {
        self.fine_clock
    }

    /// FINE-VOXEL trial: the frame clock (seconds) the next frame's level picks and fades run on.
    /// The meadow's wind clock moves with it ([`Self::set_meadow_clock`] after it sets that one
    /// alone).
    pub fn set_fine_clock(&mut self, seconds: f64) {
        self.fine_clock = seconds;
        self.set_meadow_clock(seconds);
        if let Some(f) = &mut self.fine {
            f.set_clock(seconds);
        }
    }

    /// WIND-PAUSE: the meadow wind's clock (seconds) alone: the gust field, the old single wave
    /// and the sheen that follows them (scene word 27). The fine pass's clock is untouched.
    pub fn set_meadow_clock(&mut self, seconds: f64) {
        self.meadow_clock = seconds;
        self.fine_sun.meadow_clock(seconds);
    }

    /// WIND-PAUSE: the meadow wind's clock the last frame was given (diagnostics, tests).
    pub fn meadow_clock(&self) -> f64 {
        self.meadow_clock
    }

    /// FINE-SKIN-APP: draw each fine face as an indexed quad (four vertex invocations, so
    /// four skins, where the GPU reuses them) instead of six vertices (on by default; the
    /// same picture). A capture's A/B switch.
    pub fn set_fine_indexed(&mut self, on: bool) {
        if let Some(f) = &mut self.fine { f.set_indexed(on); }
    }

    /// Capture diagnostic: each level gets a different colour. Off in the app.
    pub fn set_fine_debug_levels(&mut self, on: bool) {
        if let Some(f) = &mut self.fine { f.set_debug_levels(on); }
    }

    /// FINE-VOXEL trial: forget every instance's level (the next frame picks afresh, no fades).
    pub fn forget_fine_levels(&mut self) {
        if let Some(f) = &mut self.fine {
            f.forget_levels();
        }
    }

    /// FINE-VOXEL trial: what the last frame drew.
    pub fn fine_stats(&self) -> Option<FineStats> {
        self.fine.as_ref().map(|f| f.stats)
    }

    /// PLANT-CAP: grown plant `slot`'s copies in view on the fine pass's last prepared frame (its
    /// candidate entries a level, before any cap); `None` where it had none or there is no pass.
    pub fn fine_plant_copies(&self, slot: u32) -> Option<u32> {
        self.fine.as_ref().and_then(|f| f.plant_copies(slot))
    }

    /// PLANT-CAP-2, diagnostics: the fine pass's last prepared frame's plant draws, (model,
    /// level, faces an entry, entries); empty where there is no pass.
    pub fn fine_plant_draws(&self) -> Vec<(usize, u8, u32, u32)> {
        self.fine.as_ref().map(|f| f.plant_draws().to_vec()).unwrap_or_default()
    }

    /// RESOLVE-LEVELS: pick fine levels by the render target's pixels (the old pick; a
    /// bench's or test's comparison) or, the default, by the output picture's.
    pub fn set_levels_by_render_px(&mut self, on: bool) {
        self.levels_by_render_px = on;
    }

    /// RESOLVE-LEVELS: each in-view fine instance's pick on the last frame (model, level, the
    /// pixels a world voxel spans at its anchor in the picture levels are picked for).
    pub fn fine_picks(&self) -> &[FinePick] {
        self.fine.as_ref().map_or(&[], |f| f.picks.as_slice())
    }

    /// FAR-512: split the plant shade (its texels lit a texel a thread first: the same
    /// picture; on by default) or shade them in its one pass, as before.
    pub fn set_split_plants(&mut self, on: bool) {
        self.split_plants = on;
    }

    /// FAR-COVER-2: the far level's bricks still to build (0 without one), and what it held
    /// and did.
    pub fn far_cover_waiting(&self) -> usize { self.life.far.as_ref().map_or(0, |f| f.waiting()) }
    pub fn far_cover_stats(&self) -> Option<life::plant_far::FarStats> { self.life.far.as_ref().map(|f| f.stats) }

    pub fn map_warm_finished(&self) -> bool { self.map_pipelines.get().is_some() }

    /// A snapshot for both the frame and its idle key. Once warming completes a
    /// paused camera draws again only if its effective sun has actually changed.
    pub fn ready_look(&self, mut look: CoreLook) -> CoreLook {
        if matches!(look.sun, SunPath::Cached { .. } | SunPath::Raster { .. })
            && (self.map_failed || self.map_pipelines.get().and_then(Option::as_ref).is_none()) {
            look.sun = SunPath::HardwarePlantMarch;
        }
        look
    }

    /// A still camera continues rendering until its receiver tiles are complete.
    pub fn shadow_work_pending(&self) -> bool { self.shadow_cache.as_ref().is_some_and(|c| c.pending) }

    pub fn shadow_rebuild(&self) -> ShadowRebuild { self.shadow_rebuild }

    /// The particle pass's last frame (RS-DRAW: the swarms' dots included).
    pub fn particle_stats(&self) -> particles::ParticleStats {
        self.particles.stats
    }

    /// VIEW-DISTANCE: what the last recorded frame iterated over map copies ([`ViewCounts`]).
    pub fn view_counts(&self) -> ViewCounts {
        ViewCounts { sun_laps: self.sun_counts.0, sun_terrain_quads: self.sun_counts.1, particles: self.particles.stats.counts }
    }

    pub fn sync_shadow_feed(&mut self, feed: &super::life_feed::LifeFeed, look: CoreLook) {
        // FAR-COVER-2: the far level keeps up with the feed once a look has asked for it.
        self.life.sync_far_cover(feed, look.far_cover.is_some());
        if let SunPath::Cached { include_ground, filtered } = look.sun {
            self.shadow_cache.get_or_insert_with(Default::default).sync(feed,
                if include_ground { 0 } else { look.shadow_ground_mask }, filtered);
        } else {
            self.shadow_cache = None;
        }
    }

    /// **RF-LIFE**: what the plant pass draws from the next frame on, when the renderer's
    /// plants are built with `FEED_LIFE` ([`crate::plants::PlantMotion::feed_life`]): the
    /// GPU expansion's cells and colours ([`super::life_feed::LifeFeed::record_draw`], from
    /// this frame's encoder or an earlier one on the same queue). `None` (or no `FEED_LIFE`)
    /// draws no plants that way. A plant pixel's surface output then names its instance slot
    /// ([`super::life_feed::plant_pick_slot`]).
    pub fn set_life_draw(&mut self, draw: Option<super::life_feed::LifeDraw>) {
        self.life.life_draw = draw;
    }

    /// **RF-SWITCH**: whether the plant pass culls the expansion's cells on the GPU before it
    /// draws them ([`super::life_feed::LifeCull`]; on by default). Off draws every cell on
    /// every lap: the bench's and the tests' comparison.
    pub fn set_cull_life(&mut self, on: bool) {
        self.life.cull_life = on;
    }

    #[cfg(test)]
    pub(crate) fn set_cull_fine_plants(&mut self, on: bool) {
        self.life.cull_fine_plants = on;
    }

    #[cfg(test)]
    pub(crate) fn culled_plant_args(&self) -> Option<(&wgpu::Buffer, u64)> {
        self.life.culled_plant_args.as_ref().map(|(args, n)| (args, *n))
    }

    /// Filtered layer A's indirect buffer, byte offset and byte count.
    #[cfg(test)]
    pub(crate) fn culled_cover_args(&self) -> Option<(&wgpu::Buffer, u64, u64)> {
        self.life.culled_cover_args.as_ref().map(|(args, off, n)| (args, *off, *n))
    }

    /// HIDDEN-CULL: the list the last picture's culled records read their camera instances
    /// through (`None`: the records were not the entry cull's).
    #[cfg(test)]
    pub(crate) fn culled_remap(&self) -> Option<&wgpu::Buffer> {
        self.life.culled_remap.as_ref()
    }

    /// RF-ROOM-FIT: pin the split plant shade's room to `room` jobs a pixel (`None`: one a
    /// sample, up to four). The free camera uses two on allocation failure: overflow texels
    /// shade in the full-screen pass, keeping the same picture. A change drops the plant targets.
    pub fn set_plant_job_room(&mut self, room: Option<u64>) {
        if self.life.job_room != room {
            self.life.job_room = room;
            self.life.release_targets();
        }
    }

    /// Whether the plant pass draws the GPU expansion (`FEED_LIFE`).
    pub fn feeds_life(&self) -> bool {
        self.life.feeds_life()
    }

    /// RF-SWITCH 4b: whether the plant pass culls the expansion for `view`, leaving out every
    /// cell of the slots the fine pass draws; `false`: it draws them all (the cull off, or
    /// more laps than the cull lists), so a fine plant must not be drawn by the fine pass too.
    pub fn culls_life(&self, view: &CoreView) -> bool {
        self.life.culls_life(view)
    }

    /// Time as viewed, independent of simulation speed and render duration. Live hosts
    /// pass elapsed wall seconds; captures pass frame index / fps. Repeated or backwards
    /// time holds weather easing. `None` restores the standalone wall-clock fallback.
    pub fn set_presentation_seconds(&mut self, seconds: Option<f64>) {
        self.presentation_clock.seconds = seconds;
    }

    /// Capture-only wind target in dry packet peaks. Rain still uses the renderer's
    /// actual eased falling amount. Never called by the app or the cube.
    pub fn set_water_weather_wind(&mut self, wind: Option<f32>) {
        self.water_weather_wind = wind;
    }

    /// Capture-only: start an independent weather arm without inheriting the last arm.
    pub fn reset_water_weather(&mut self) {
        self.water_weather = Default::default();
        self.meadow_weather = Default::default();
    }

    /// Request the water-composited centre sample for diagnostics. The app
    /// displays the antialiased colour and never reads this extra 8 bytes/pixel.
    pub fn set_water_centre(&mut self, on: bool) {
        if self.water_centre != on {
            self.water_centre = on;
            self.release_targets();
        }
    }

    /// VRAM: draw the motion output (`outputs().motion`) from the next frame (off by
    /// default: no pass reads it, and at 3840x2160 it is 64 MiB and the mesh's motion pass).
    /// A change makes the targets anew at the next frame.
    pub fn set_motion(&mut self, on: bool) {
        if on != self.motion {
            self.motion = on;
            self.release_targets();
        }
    }

    /// Whether the motion output is drawn ([`Self::set_motion`]).
    pub fn motion(&self) -> bool {
        self.motion
    }

    /// PLANT-MV: whether the last frame's resolve was FSR's with object motion on, so the plant
    /// feed should fill last picture's tips (`LifeFeed::set_previous_tips`).
    pub fn object_motion(&self) -> bool {
        self.temporal.as_ref().and_then(|t| t.fsr()).is_some_and(|f| f.object_motion)
    }

    /// FSR-ON: what resolved the last Smooth frame, `"fsr"` or `"own"` (the game's own); `None`
    /// while the frames are not Smooth's. Where FSR cannot run ([`Self::fsr_refused`]) a look
    /// asking for FSR is drawn by the own resolve, and this says so.
    pub fn smooth_resolve_drawn(&self) -> Option<&'static str> {
        self.temporal.as_ref().map(|t| if t.fsr().is_some() { "fsr" } else { "own" })
    }

    /// FSR-ON: why FSR's resolve could not be made on this device (it is not tried again), or
    /// `None` while it has not failed.
    pub fn fsr_refused(&self) -> Option<&str> {
        self.fsr_refused.as_deref()
    }

    /// FSR-ON: the one place the resolve for Smooth's frames is chosen and made. FSR where
    /// the look asks for it and the device can run it; the game's own resolve otherwise. The
    /// first FSR resolve that cannot be made (the device lacks FSR's features or limits, or
    /// its context fails) is logged once and remembered, so each later frame takes the own
    /// resolve without trying again or erring.
    fn make_resolve(&mut self, gpu: &Gpu, size: (u32, u32), scene: (u32, u32), fsr: Option<temporal::FsrSettings>)
        -> Result<temporal::Resolve> {
        if fsr.is_some() && self.fsr_refused.is_none() {
            match temporal::Resolve::new(gpu, size, scene, &self.resolve_layout, &self.temporal_pipes, fsr) {
                Ok(r) => return Ok(r),
                Err(e) => {
                    let why = format!("{e:#}");
                    eprintln!("cubarium: FSR cannot run on this device ({why}); Smooth is drawn by the game's own resolve");
                    self.fsr_refused = Some(why);
                }
            }
        }
        temporal::Resolve::new(gpu, size, scene, &self.resolve_layout, &self.temporal_pipes, None)
    }

    fn drop_temporal(&mut self) {
        if self.temporal.take().is_some() {
            self.sky.clear_atmos();
        }
    }

    /// Forget last frame's view: the next frame's motion is zero.
    pub fn reset_history(&mut self) {
        self.drop_temporal();
        self.prev_view_proj = None;
        self.prev_bend = None;
    }

    /// The camera's focus moved by `-shift` voxels in x (`CoreCamera::wrap`): carry last
    /// frame's view across, so the motion stays right.
    pub fn shift_history(&mut self, shift: f32) {
        if let Some(m) = &mut self.prev_view_proj {
            *m = camera::shifted_x(m, shift);
        }
        if let Some(b) = &mut self.prev_bend {
            b.at[0] -= shift;
        }
    }

    /// FREE-CAM-OOM: drop everything sized by the picture: the core's targets and every
    /// pass's images, lists and groups over them (the mesh primary's, the water's, the life
    /// passes', the sky's and bloom's, the particles' group). All are made again on the next
    /// frame. Called before a resize allocates (so the old size is freed before the new one is
    /// made, not after), when the free camera is put away, and after an allocation failed (so
    /// nothing made then is drawn with).
    pub fn release_targets(&mut self) {
        self.temporal = None;
        self.upscale = None;
        self.image_aa = None;
        self.targets = None;
        self.plan_marks.release_target();
        if let Some(plan) = &mut self.plan_pass { plan.targets = None; }
        if let Some(s) = &mut self.sensor_pass { s.release(); }
        self.drew_plan = false;
        self.sky.targets = None;
        self.life.release_targets();
        if let Some(m) = &mut self.mesh {
            m.release_targets();
        }
        self.water_layer.release_targets();
        self.particles.release_targets();
        self.cloud_layer.release_targets();
    }

    /// FREE-CAM-OOM: the plants' visibility drawn at no more than `cap` samples an axis
    /// (`None`: as configured; `Some(1)` is the plants without supersampling, their edges
    /// stepped at the picture's pixels). A change drops the plant targets.
    pub fn cap_plant_supersample(&mut self, cap: Option<u32>) {
        self.fit_plant_cap = cap;
    }

    /// The plants' supersample drawn, and as configured.
    pub fn plant_supersample(&self) -> (u32, u32) {
        self.life.plant_aa()
    }

    /// The last [`Self::record_timed`] frame was not submitted (its encoder dropped): its
    /// timing slot is given back.
    pub fn timed_discarded(&mut self) {
        self.timing.discard();
    }

    /// Whether the targets were made anew.
    fn ensure_targets(&mut self, gpu: &Gpu, size: (u32, u32), output_size: (u32, u32), hdr_on: bool) -> bool {
        if self.targets.as_ref().is_some_and(|t| t.size == size && t.output_size == output_size && t.motion_on == self.motion && t.hdr_on == hdr_on) {
            return false;
        }
        // FREE-CAM-OOM: the old size's images go before the new size's are made.
        self.release_targets();
        use wgpu::TextureFormat as F;
        use wgpu::TextureUsages as U;
        let s = (size.0, size.1, 1);
        let d2 = wgpu::TextureDimension::D2;
        let rw = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC;
        let colour = image(gpu, "core colour", s, d2, F::Rgba16Float, rw);
        // The life passes draw over the dry final colour; water writes its own final colour.
        let final_ = image(gpu, "core final colour", s, d2, F::Rgba16Float, rw | U::RENDER_ATTACHMENT);
        // Keep the same bind layout when the extra centre output is disabled.
        // The shade skips its stores and dry tiles skip the centre read too.
        let wet_size = if self.water_centre { s } else { (1, 1, 1) };
        let wet = image(gpu, "core colour with water", wet_size, d2, F::Rgba16Float, rw);
        let water = image(gpu, "core water depth", s, d2, F::R32Float, rw | U::RENDER_ATTACHMENT);
        let wet_surface = image(gpu, "core surface with water", s, d2, F::Rgba32Uint, rw);
        let final_wet = image(gpu, "core final colour with water", s, d2, F::Rgba16Float, rw);
        let life = image(gpu, "core life layer", s, d2, F::Rgba16Float, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let depth = image(gpu, "core depth", s, d2, F::Rg32Float, rw);
        let surface = image(gpu, "core surface", s, d2, F::Rgba32Uint, rw);
        // VRAM: the motion at the picture's size only while asked for.
        let motion = image(gpu, "core motion", if self.motion { s } else { (1, 1, 1) }, d2, F::Rg32Float, rw);
        // HDR-OUTPUT: Rgba16Float linear display output when HDR is on; otherwise Rgba8UnormSrgb
        // with a non-sRGB view for IMAGE-AA (FXAA/SMAA).
        let (srgb, srgb_encoded) = if hdr_on {
            let hdr_texture = gpu.sized_texture(&wgpu::TextureDescriptor {
                label: Some("core hdr"),
                size: wgpu::Extent3d { width: output_size.0, height: output_size.1, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: d2, format: F::Rgba16Float,
                usage: U::RENDER_ATTACHMENT | U::COPY_SRC, view_formats: &[],
            });
            (Image { view: hdr_texture.create_view(&Default::default()), texture: hdr_texture }, None)
        } else {
            let srgb_texture = gpu.sized_texture(&wgpu::TextureDescriptor {
                label: Some("core srgb"),
                size: wgpu::Extent3d { width: output_size.0, height: output_size.1, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: d2, format: F::Rgba8UnormSrgb,
                usage: U::RENDER_ATTACHMENT | U::COPY_SRC, view_formats: &[image_aa::ENCODED],
            });
            let encoded = srgb_texture.create_view(&wgpu::TextureViewDescriptor { format: Some(image_aa::ENCODED), ..Default::default() });
            (Image { view: srgb_texture.create_view(&Default::default()), texture: srgb_texture }, Some(encoded))
        };
        fn tv(i: &Image) -> wgpu::BindingResource<'_> {
            wgpu::BindingResource::TextureView(&i.view)
        }
        let primary_group = group(gpu, "core primary outputs", &self.primary_layout, &[
            (0, wgpu::BindingResource::TextureView(&colour.view)),
            (1, wgpu::BindingResource::TextureView(&depth.view)),
            (2, wgpu::BindingResource::TextureView(&surface.view)),
            (3, wgpu::BindingResource::TextureView(&motion.view)),
        ]);
        let resolve_group = [&final_, &final_wet].map(|src| {
            group(gpu, "core resolve", &self.resolve_layout, &[(0, tv(src))])
        });
        self.target_generation += 1;
        self.targets = Some(Targets {
            surface_jitter: [0.; 2],
            output_size, size,
            generation: self.target_generation,
            colour,
            wet,
            water_centre: self.water_centre,
            water,
            wet_surface,
            final_wet,
            life,
            final_,
            depth,
            surface,
            motion,
            motion_on: self.motion,
            hdr_on,
            srgb,
            srgb_encoded,
            ray: None,
            primary_group,
            resolve_group,
        });
        true
    }

    /// Keep the refine allocation only while a ray primary needs it.
    fn ensure_ray_targets(&mut self, gpu: &Gpu, ray: bool) {
        let t = self.targets.as_mut().unwrap();
        if !ray {
            t.ray = None;
            return;
        }
        if t.ray.is_some() {
            return;
        }
        let size = t.size;
        let list = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core refine list"),
            size: 16 + 4 * u64::from(size.0) * u64::from(size.1),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        fn tv(i: &Image) -> wgpu::BindingResource<'_> {
            wgpu::BindingResource::TextureView(&i.view)
        }
        let refine_group = group(gpu, "core refine", &self.refine_layout, &[
            (4, list.as_entire_binding()),
            (5, tv(&t.final_)),
            (6, tv(&t.colour)),
            (7, tv(&t.surface)),
        ]);
        let flag_group = group(gpu, "core flag", &self.flag_layout, &[
            (0, tv(&t.colour)),
            (1, tv(&t.final_)),
            (2, list.as_entire_binding()),
            (3, self.post_buffer.as_entire_binding()),
            (4, tv(&t.water)),
        ]);
        t.ray = Some(RayTargets { list, refine_group, flag_group });
    }

    /// Hierarchy for volume walks (figure shadows, fog). The 4³ (rgba32uint) and
    /// 16³ (r32uint) levels both carry terrain (1), drawn parts (2), sun blockers (4)
    /// and water (8) in red. Level 1 also carries per-cell sun masks.
    pub fn bricks(&self) -> (&wgpu::TextureView, &wgpu::TextureView) {
        (&self.bricks.l1.view, &self.bricks.l2.view)
    }

    /// The outputs at the last drawn size.
    pub fn outputs(&self) -> Option<CoreOutputs<'_>> {
        let t = self.targets.as_ref()?;
        Some(CoreOutputs {
            colour: &t.final_colour(self.drew_water).view,
            centre: if self.drew_water { t.water_centre.then_some(&t.wet.view) } else { Some(&t.colour.view) },
            dry: &t.colour.view,
            water: self.drew_water.then_some(&t.water.view),
            depth: &t.depth.view,
            surface: &t.final_surface(self.drew_water).view,
            motion: t.motion_on.then_some(&t.motion.view),
            shown: if self.drew_plan {
                self.plan_pass.as_ref()?.targets.as_ref().map(|p| &p.shown.view)
            } else { self
                .sky_look
                .on
                .then(|| self.sky.targets.as_ref().map(|s| &s.shown.view))
                .flatten() },
        })
    }

    /// Record a frame of `renderer`'s newest world through `view` at `size` into `encoder`,
    /// its passes stamped into `timing` ([`STAMPS`] stamps) when given.
    pub fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
        timing: Option<&super::timing::Frame>,
    ) -> Result<()> {
        // GPU-PROF: the first stamp before anything the core encodes (`pre` in `STAMP_LAPS`).
        if let Some(f) = timing {
            f.stamp(encoder, 29);
        }
        let look = self.ready_look(look);
        self.meadow_frame(renderer, view, &look);
        self.fine_sun.set_rock_look(look.rock);
        // AA-SETTINGS: one sample a pixel (Smooth, Off) draws the plants at one sample too.
        self.life.cap_plant_aa(if look.one_sample() { Some(1) } else { self.fit_plant_cap });
        self.scene_draws = 0;
        // TAA-2: the plan view keeps today's single centred draw (its passes read the surface).
        let Some(settings) = look.temporal.filter(|_| look.plan.amount <= 0.0) else {
            self.drop_temporal();
            return self.record_scaled(gpu, encoder, renderer, view, look, size, timing);
        };
        self.drop_upscale();
        ensure!(look.primary == (Primary::Mesh { samples: 1 }), "temporal resolve needs the one-sample mesh");
        let scene = temporal::scene_size(size, settings.render_ratio);
        // FSR-PORT: a change between the game's resolve and FSR (or of FSR's settings) makes
        // the resolve afresh, as a resize does: its history starts cold. FSR-ON: on a device
        // where FSR cannot run, a look asking for it keeps the own resolve ([`Self::make_resolve`]).
        let fsr = look.fsr.filter(|_| self.fsr_refused.is_none());
        let mut taa = match self.temporal.take().filter(|t| t.size == size &&
            (t.coverage.texture.width(), t.coverage.texture.height()) == scene && t.fsr() == fsr) {
            Some(taa) => taa,
            None => {
                self.sky.clear_atmos();
                self.make_resolve(gpu, size, scene, fsr)?
            }
        };
        // The life clock: animals, plant sway and water move only when it moves. The fine
        // pass's clock is the presenter's and runs on a paused world too: it counts only while
        // something the pass draws moves with it (a pose changed, a fade running). Counted
        // always, a paused still view never converged: every animal pixel took its jittered
        // sample alone each frame and its edges flickered (RESOLVE-DEFAULT).
        // A change of the figures drawn (a body posed, highlighted, come or gone) moves the
        // animals as the clock does: their pixels start afresh and learn their range again.
        let clock = (renderer.frame_clock(), self.fine_clock, renderer.figures_version(), self.meadow_clock);
        let fine_moves = self.fine.as_mut().is_some_and(|f| f.take_moved());
        let life_moves = self.life_clock.is_some_and(|(frame, fine, figures, _)|
            frame != clock.0 || figures != clock.2 || (fine != clock.1 && fine_moves));
        let meadow_moves = self.fine_sun.layered_wind()
            && self.life_clock.is_some_and(|(_, _, _, meadow)| meadow != clock.3);
        self.life_clock = Some(clock);
        let laps = [self.world_size.0 as f32, if self.wrap_z { self.world_size.2 as f32 } else { 0.0 }];
        let facts = temporal::FrameFacts { size, settings, epoch: look.camera_epoch, sun: look.sun, laps, life_moves, meadow_moves, life_drawn: look.life };
        let jittered = taa.begin(*view, facts);
        let drawn = self.record_world(gpu, encoder, renderer, &jittered, look, scene, timing, Some((Bring::Temporal(&mut taa), view)));
        if drawn.is_ok() {
            self.temporal = Some(taa);
        } else {
            self.sky.clear_atmos();
        }
        drawn
    }

    /// AA-SETTINGS: a frame without the temporal resolve. At [`CoreLook::upscale`] 1 (or in the
    /// plan view) the world is drawn at `size`, as before; above 1 at the scaled size, brought
    /// up bilinearly ([`upscale`]) where the temporal resolve sits.
    fn record_scaled(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
        timing: Option<&super::timing::Frame>,
    ) -> Result<()> {
        let scene = temporal::scene_size(size, look.upscale);
        if scene == size || look.plan.amount > 0.0 {
            self.drop_upscale();
            return self.record_world(gpu, encoder, renderer, view, look, size, timing, None);
        }
        let mut up = match self.upscale.take().filter(|u| u.size == size && u.scene == scene) {
            Some(up) => up,
            None => {
                self.sky.clear_atmos();
                upscale::Upscale::new(gpu, size, scene, &self.resolve_layout, &self.upscale_pipes)
            }
        };
        let low = upscale::scene_view(view, size, scene);
        let drawn = self.record_world(gpu, encoder, renderer, &low, look, scene, timing, Some((Bring::Upscale(&mut up), view)));
        if drawn.is_ok() {
            self.upscale = Some(up);
        } else {
            self.sky.clear_atmos();
        }
        drawn
    }

    fn drop_upscale(&mut self) {
        if self.upscale.take().is_some() {
            self.sky.clear_atmos();
        }
    }

    fn record_world(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        view: &CoreView,
        mut look: CoreLook,
        size: (u32, u32),
        timing: Option<&super::timing::Frame>,
        mut temporal: Option<(Bring<'_>, &CoreView)>,
    ) -> Result<()> {
        self.scene_draws += 1;
        #[cfg(test)]
        {
            self.life.culled_plant_args = None;
            self.life.culled_cover_args = None;
            self.life.culled_remap = None;
        }
        // The atmosphere's framing is the centred camera's.
        let output_size = temporal.as_ref().map_or(size, |t| t.0.size());
        let sky = self.sky_look.resolved_focus(temporal.as_ref().map_or(view, |t| t.1), output_size, self.world_size, self.wrap_z);
        let plan_on = look.plan.amount > 0.0;
        let plan_only = look.plan.amount >= 1.0;
        let normal_sky = sky.on && !plan_only;
        // Carry one shared cutoff to every raster layer; the ray's colour is completed
        // by the atmosphere pass with the identical distance curve.
        let (torus_start, torus_full) = self.torus_depths(look.horizon);
        let full_haze = if look.haze && self.sky_look.on {
            torus_full
        } else {
            0.0
        };
        let haze_view = self.drawn_view(view, &look);
        let view = &haze_view;
        let (_, world) = renderer
            .world_inputs()
            .context("the renderer has not finished a frame yet")?;
        let rebuilt = self.ensure_targets(gpu, size, output_size, look.hdr.enabled);
        self.ensure_ray_targets(gpu, matches!(look.primary, Primary::Ray));
        let mesh_samples = match look.primary {
            Primary::Ray => None,
            Primary::Mesh { samples } => {
                // ASTRA D1: only the count asked for has to be offered.
                super::mesh_core::samples_offered(gpu, samples, self.sample_offer)?;
                Some(samples)
            }
        };
        if mesh_samples.is_some() {
            self.bring_meshes_up(gpu, renderer)?;
            #[cfg(feature = "rtx")]
            {
                let at = std::time::Instant::now();
                self.hardware_sun_frame(gpu, &look, renderer.params().reflect_cells)?;
                self.hw.frame_ms = at.elapsed().as_secs_f64() * 1e3;
            }
        }
        if let Some(mesh) = self.mesh.as_mut() {
            mesh.set_traced_water(mesh_samples.is_some() && look.water && look.water_screen.is_none() && look.water_weather.is_none());
        }
        // The reference's n x n is the ray primary's; the mesh's camera is one ray a pixel.
        let samples = match look.aa {
            Antialias::Everywhere { samples } if mesh_samples.is_none() => samples.max(1) | 1,
            _ => 1,
        };
        // SKYCUT-BOUND: the slicer's sky fan cast (this frame's share of it) ahead of the
        // passes, and the cut its cells are whole for drawn: the asked one once they are.
        let asked = view.visible_top(self.world_size.1) as u32;
        let shown_top = self.sky_cut.ensure(gpu, encoder, world, asked, look.skip);
        self.follow_sky_cut(gpu);
        let shown;
        let view = if shown_top == asked {
            view
        } else {
            shown = CoreView { slice: skycut::slice_for(shown_top, self.world_size.1), ..*view };
            &shown
        };
        let top = shown_top as i32;
        let r = &view.rays;
        let mut block = Vec::with_capacity(CAM_BYTES as usize);
        let mut put = |v: [f32; 3], w: f32| {
            for x in [v[0], v[1], v[2], w] {
                block.extend_from_slice(&x.to_le_bytes());
            }
        };
        put(r.origin, size.0 as f32);
        put(r.origin_x, size.1 as f32);
        put(r.origin_y, r.reach);
        put(r.dir, top as f32);
        put(r.dir_x, samples as f32);
        put(r.dir_y, f32::from(plan_only));
        let vine_mode = match self.vine_depth_reference {
            Some(VineDepthReference::Terrain) => 2.0,
            Some(VineDepthReference::Figure) => 3.0,
            None => f32::from(mesh_samples == Some(1) && super::mesh_core::vine_feedback()),
        };
        put(view.forward, vine_mode);
        let prev = self.prev_view_proj.unwrap_or(view.view_proj);
        for col in prev {
            for x in col {
                block.extend_from_slice(&x.to_le_bytes());
            }
        }
        let edges = match look.edges {
            EdgeRules::Off => 0u32,
            EdgeRules::Fixed => 1,
            EdgeRules::Facing => 2,
        };
        let passed = look.life && self.life.draws_plants();
        for x in [edges, look.stamped as u32 | (passed as u32) << 1, look.haze as u32, (!look.skip) as u32] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        // Rings retain their original base-haze start; tori are clear until the new cutoff.
        let haze_start = if self.wrap_z {
            torus_start
        } else {
            sky.focus_depth - 0.5 * self.world_size.2 as f32
        };
        let by_distance = if self.wrap_z {
            self.torus_haze_curve
        } else if sky.haze == HazeRule::Distance { 1.0f32 } else { 0.0 };
        for x in [haze_start, by_distance, full_haze, view.haze_full] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        for x in [look.water as u32, look.water_smooth as u32, look.stream.code(), self.water_far] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        // HORIZON: this frame's bend and last frame's, for the motion (`CoreCam::bend`).
        let prev_bend = self.prev_bend.unwrap_or(view.bend);
        for x in view.bend.row().into_iter().chain(prev_bend.row()) {
            block.extend_from_slice(&x.to_le_bytes());
        }
        debug_assert_eq!(block.len() as u64, CAM_BYTES, "the camera block is CoreCam's size");
        gpu.queue.write_buffer(&self.cam_buffer, 0, &block);
        if let Some((_, c)) = &temporal {
            // TAA-2: the same block with the centred rays, copied over the camera after the
            // resolve (a queue write would land before the whole submission).
            let r = &c.rays;
            for (i, v) in [r.origin, r.origin_x, r.origin_y, r.dir, r.dir_x, r.dir_y].iter().enumerate() {
                for k in 0..3 {
                    block[16 * i + 4 * k..16 * i + 4 * k + 4].copy_from_slice(&v[k].to_le_bytes());
                }
            }
            block[12..16].copy_from_slice(&(output_size.0 as f32).to_le_bytes());
            block[28..32].copy_from_slice(&(output_size.1 as f32).to_le_bytes());
            gpu.queue.write_buffer(&self.cam_centred, 0, &block);
        }
        let (threshold, adaptive) = match look.aa {
            Antialias::Adaptive { threshold } => (threshold, 1.0f32),
            _ => (1.0, 0.0),
        };
        // The flag pass copies the colour into the final colour (the ray primary's; the mesh's
        // samples write their own).
        let post: Vec<u8> = [threshold, adaptive, 0.0, 0.0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.post_buffer, 0, &post);
        // REAL-LIGHT + HDR-OUTPUT: the resolve's tone and HDR uniform block (`rcore_post.wgsl`'s
        // `resolveTone`, group 1), shared by both SDR `resolve` and HDR `resolve_hdr`.
        let resolve_tone = resolve_tone_uniform(renderer.look().light_model, &renderer.params().real, look.hdr);
        gpu.queue.write_buffer(&self.tone_buffer, 0, bytemuck::cast_slice(&resolve_tone));
        if normal_sky {
            let t = self.targets.as_ref().unwrap();
            self.sky.ensure_targets(gpu, t, &self.resolve_layout);
        }
        let t = self.targets.as_ref().unwrap();
        if let Some(ray) = &t.ray {
            gpu.queue.write_buffer(&ray.list, 0, bytemuck::cast_slice(&[0u32, 1, 1, 0]));
        }
        self.prev_view_proj = Some(view.view_proj);
        self.prev_bend = Some(view.bend);

        // VINE-PREP: the CPU's clock at each stamp too ([`Self::record_cpu_us`]).
        let cpu_at = std::time::Instant::now();
        let cpu_us: [std::cell::Cell<u32>; STAMPS as usize] = std::array::from_fn(|_| std::cell::Cell::new(0));
        let cut = self.cut.clone();
        let stamp = |encoder: &mut wgpu::CommandEncoder, i: u32| {
            cpu_us[i as usize].set(cpu_at.elapsed().as_micros().max(1) as u32);
            if let Some(f) = timing {
                f.stamp(encoder, i);
            }
            // FINISH-ASIDE: the part recorded so far to a helper, as soon as its last pass is.
            if let Some(c) = &cut
                && CUT_AT.contains(&i)
            {
                let done = std::mem::replace(encoder, gpu.encoder(c.label));
                let part = c.aside.finish(done);
                c.parts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(part);
            }
        };
        stamp(encoder, 0);
        // MODELS-SHADOW: the fine pass's frame first, so its models' sun map is drawn before
        // anything is shaded with the sun ([`fine_sun`]).
        let mut raster = life::raster_sun::Frame::new(look.sun, self.world_size, self.wrap_z, renderer.world_sun());
        let mut cached = None;
        self.shadow_rebuild = ShadowRebuild::default();
        if matches!(look.sun, SunPath::Cached { .. }) && let Some(r) = &raster && r.window.is_some() {
            let pipes = self.map_pipelines.get().unwrap().as_ref().unwrap();
            let updated = self.shadow_cache.get_or_insert_with(Default::default)
                .update(gpu,encoder,renderer,world,&self.life,view,&pipes.tiles,r,look,top);
            match updated {
                Ok((active, map, counts)) => {
                    self.shadow_rebuild = counts.rebuild;
                    if std::env::var_os("CUBARIUM_SHADOW_COUNTS").is_some() {
                        eprintln!("shadow_tiles tiles={} candidates={} caster_triangles={} clears={} copies_bytes={} swap={} indexed_pages={}", counts.tiles,
                            counts.blocks*32, counts.blocks as u64 * 32 * u64::from(life::shadow_tiles::TRIANGLES_PER_CELL), counts.clears,
                            u64::from(r.side).pow(2)*4,u8::from(counts.rebuild.swapped),counts.indexed);
                        eprintln!("shadow_rebuild in_progress={} started={} visible={} front_owed={} front_edits={} back_owed={} back_edits={} back_indexed={} drift={:.2} shown_a={:.5} shown_b={:.5} sun_a={:.5} sun_b={:.5} kx={:.4} kz={:.4}",
                            u8::from(counts.rebuild.in_progress), u8::from(counts.rebuild.started), counts.visible, counts.front_owed, counts.front_edits,
                            counts.back_owed, counts.back_edits, u8::from(counts.back_indexed), counts.drift,
                            counts.shown_slopes[0], counts.shown_slopes[1], counts.sun_slopes[0], counts.sun_slopes[1], counts.texels_per_voxel[0], counts.texels_per_voxel[1]);
                    }
                    raster = Some(active);
                    cached = Some(map);
                }
                Err(e) => {
                    self.map_failed = true;
                    self.shadow_cache = None;
                    look.sun = SunPath::March;
                    raster = None;
                    eprintln!("cubarium: using traced sun because its map could not be allocated: {}", format!("{e:#}").split_whitespace().collect::<Vec<_>>().join(" "));
                }
            }
        } else if let Some(c) = &mut self.shadow_cache {
            c.pause();
        }
        let mut tiles = (mesh_samples == Some(1) && super::mesh_core::masked_vines())
            .then(|| layer_b::FigureTiles::new(size));
        let mut window = raster.as_ref().and_then(|r| r.window);
        if look.life && let Some(f) = &mut self.fine {
            let life_draw = self.life.life_draw.as_ref().filter(|_| self.life.feeds_life());
            // RESOLVE-LEVELS: levels are picked for the output picture (`levels_by_render_px`
            // keeps the old pick on the render target, for the bench alone).
            let lod_size = if self.levels_by_render_px { size } else { output_size };
            let centred = temporal.as_ref().map_or(*view, |t| *t.1);
            f.cover_far_px = look.meadow.cover_far_px;
            let frame = f.prepare(gpu, renderer, view, &centred, size, lod_size, life_draw, raster.as_ref(),
                tiles.as_mut().filter(|_| super::mesh_core::geometry_vine_bounds()))?;
            window = frame.sun_window().or(window);
            self.life.fine = Some(frame);
        }
        let casting = self.life.fine.as_ref().filter(|_| window.is_some()).map_or(&[][..], |f| f.casting_plants.as_slice());
        let side = raster.as_ref().map_or(fine_sun::MAP, |r| r.side);
        self.fine_sun.write(gpu, window, casting, raster.as_ref().map_or(0, |r| r.mode), side,
            raster.as_ref().is_some_and(|r| r.still_plants));
        self.fine_sun.resize_map(gpu, side);
        let mut sun_pose = None;
        if let Some(r) = &raster && r.window.is_some() {
            let pipes = self.map_pipelines.get().unwrap().as_ref().unwrap();
            if let Some(map) = &cached {
                encoder.copy_texture_to_texture(map.as_image_copy(),self.fine_sun.map.as_image_copy(),map.size());
            }
            let (quads, pose) = pipes.raster.record(&mut self.raster_cull, gpu, encoder, r, &self.fine_sun.view, cached.is_some(), &mut self.life,
                self.mesh.as_mut(), renderer, world, shown_top, &stamp)?;
            sun_pose = Some(pose);
            self.sun_counts = (r.laps.len() as u32, quads);
        } else {
            self.sun_counts = (0, 0);
            stamp(encoder, 23);
            stamp(encoder, 24);
            if window.is_some() && let Some(frame) = &self.life.fine {
                let mut pass = life::raster_sun::depth_pass(encoder, &self.fine_sun.view, "core fine sun", true);
                frame.draw_sun(&mut pass);
            }
        }
        stamp(encoder, 25);
        if window.is_some() { self.fine_sun.record_copy(encoder); }
        stamp(encoder, 26);
        // SENSOR: the sensor view's slots and look (not in the plan view); off, its targets go.
        let sensor_on = look.sensor.on() && look.life && !plan_on;
        let sensor_slots = if sensor_on {
            let t = self.targets.as_ref().unwrap();
            let pass = self.sensor_pass.get_or_insert_with(|| sensor::SensorPass::new(gpu));
            Some(pass.prepare(gpu, t, look.sensor))
        } else {
            if let Some(s) = &mut self.sensor_pass { s.release(); }
            None
        };
        let t = self.targets.as_ref().unwrap();
        let plan_at = std::time::Instant::now();
        let figure_layers = look.life.then(|| self.life.plan_figures(renderer, view, size, tiles.as_mut(), sun_pose));
        // SENSOR stage 2: the chosen animals' rects on screen this frame, and which of this
        // frame's figures are theirs, for the record.
        if let (Some(pass), Some(layers), Some(slots)) = (self.sensor_pass.as_mut(), figure_layers.as_ref(), sensor_slots.as_ref()) {
            let boxes = self.life.sensor_boxes(renderer, view, size, layers, slots, self.fine.as_mut());
            let pairs = self.life.sensor_figures(renderer, layers, slots);
            let by = self.life.sensor_drawn_by(renderer, layers, slots);
            pass.place(gpu, encoder, t, &self.cam_buffer, &boxes, &pairs, by);
        }
        self.figure_plan_us = plan_at.elapsed().as_micros() as u32;
        let eff_cap = self.effective_shade_cap(size.1);
        if let (Some(samples), Some(mesh)) = (mesh_samples, self.mesh.as_mut()) {
            // MESH-PRIMARY: the meshes rastered into the core's own targets.
            let out = super::mesh_core::CoreTargets {
                centre: &t.colour.view,
                depth: &t.depth.view,
                surface: &t.surface.view,
                motion: t.motion_on.then_some(&t.motion.view),
                final_: &t.final_.view,
                generation: t.generation,
            };
            let inner = |e: &mut wgpu::CommandEncoder, i: u32| match i {
                1 => stamp(e, 11),
                2 => stamp(e, 12),
                5 => stamp(e, 15),
                6 => stamp(e, 16),
                7 => stamp(e, 17),
                _ => {}
            };
            let cap = eff_cap;
            let shared = self.shade_cap_pinned.is_none() && cap.texels == 1;
            mesh.one_light_band = if shared {
                super::mesh_core::one_light_band(view, renderer.params().s, samples, self.shade_cap.under_px, renderer.params().one_light_full_px)
            } else { [0.0; 2] };
            let anchor = self.one_light_anchor.unwrap_or(renderer.params().one_light_anchor);
            mesh.one_light_texel = anchor == crate::voxel::OneLightAnchor::Texel;
            // The enlarged side of the blend keeps the previous class-aware cap.
            mesh.set_shade_cap(if shared { super::mesh_core::ShadeCap { texels: 3, ..cap } } else { cap });
            mesh.set_floor_room_cap(self.floor_room_cap);
            mesh.set_split_extra(self.split_extra);
            mesh.set_recast_probes(self.recast_probes);
            let glyphs = look.stamped.then_some(passed);
            if let Some(mask) = &tiles {
                gpu.queue.write_buffer(&mesh.figure_tiles, 0, bytemuck::cast_slice(&mask.words));
            }
            mesh.record_into(gpu, encoder, world, &self.cam_group, view, samples, size, out, glyphs, &inner)?;
        } else {
            stamp(encoder, 11);
            stamp(encoder, 12);
            stamp(encoder, 16);
            stamp(encoder, 17);
            stamp(encoder, 15);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core primary"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.primary);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            pass.set_bind_group(2, &t.primary_group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        stamp(encoder, 1);
        // The mesh's samples antialias the dry pixels: no flag and no ray refine.
        if mesh_samples.is_none() {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core flag"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.flag);
            pass.set_bind_group(0, &t.ray.as_ref().unwrap().flag_group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        stamp(encoder, 2);
        if mesh_samples.is_none() {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core refine"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.refine);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            pass.set_bind_group(2, &t.ray.as_ref().unwrap().refine_group, &[]);
            pass.dispatch_workgroups_indirect(&t.ray.as_ref().unwrap().list, 0);
        }
        stamp(encoder, 3);
        // SENSOR: armed or not; on an armed frame the record's planes cleared and the ground
        // behind the plants kept, as the terrain alone left the surface.
        if let Some(s) = self.sensor_pass.as_ref().filter(|_| sensor_on) {
            s.begin(encoder, look.water);
        }
        stamp(encoder, 30);
        // WATER-RASTER's order: the life passes, then the water over them and the dry picture,
        // then the sky. With the water on, the life passes draw into a layer of their own (it
        // starts clear) that the water composes: under the surface where they are behind it.
        if look.water && look.life {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core life layer"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.life.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        // PLANT-MV: the velocity target starts each picture as "nobody wrote" (FSR with object
        // motion only), whether or not the life passes run.
        let object_motion = match temporal.as_ref() {
            Some((Bring::Temporal(taa), _)) => {
                taa.clear_velocity(encoder);
                taa.object_motion()
            }
            _ => None,
        };
        if let Some(layers) = figure_layers {
            // COVER-CULL: a settled cover brick's box needs the wind's bound and a bounded view
            // (in every view: a brick wholly off the picture rasterises nothing, so it asks for
            // nothing); the terrain's tiles may skip one on the mesh path, four samples, or one
            // sample under the card's cull of every entry (`CoreTargets::cover_terrain`).
            let cover_wind = self.fine_sun.cover_wind().filter(|_| view.view_proj.iter().flatten().all(|v| v.is_finite())
                && view.bend.row().into_iter().all(|v| v.abs() <= 32768.0));
            let cover_samples = match mesh_samples {
                Some(4) => true,
                Some(1) => super::life_feed::entry_cull_on(),
                _ => false,
            };
            let core = life::CoreTargets {
                motion: object_motion,
                cover_wind,
                cover_terrain: cover_wind.is_some() && cover_samples && self.vine_depth_reference.is_none()
                    && view.rays.reach > 0.0 && view.rays.reach.is_finite(),
                figure_coverage: temporal.as_ref().and_then(|(r, _)| r.coverage()),
                colour: if look.water { &t.life.view } else { &t.final_.view },
                depth: &t.depth.view,
                surface: &t.surface.view,
                generation: t.generation,
                sensor: self.sensor_pass.as_ref().filter(|_| sensor_on).and_then(|s| s.record()),
            };
            self.life.set_plant_lod(eff_cap.plants_under_px);
            self.life.set_lod_size(if self.levels_by_render_px { size } else { output_size });
            self.life.set_split_shade(self.split_plants);
            // FAR-512: the plants' sun in hardware where the terrain's was this frame.
            #[cfg(feature = "rtx")]
            let hw = match (&self.hw.rtx, &self.hw.pipes) {
                (Some(rtx), Some(p)) if mesh_samples.is_some() && self.hw.drawn && !self.hw.plants_off => {
                    // STEP4-MEASURE: the timing-only terrain sun's plant shade is the
                    // structures' own (compiled with its mesh passes, `MeshRtx::prepare`).
                    let shade = if matches!(look.sun, SunPath::HardwareTerrain | SunPath::Raster { terrain_ray: true, .. }) { rtx.terrain_plant_shade() } else { p.plant_shade() };
                    shade.map(|shade| life::PlantHw { shade, tlas: rtx.tlas(), epoch: self.hw.epoch })
                }
                _ => None,
            };
            #[cfg(not(feature = "rtx"))]
            let hw = None;
            #[cfg(feature = "rtx")]
            let fine_hw = if let Some(rtx) = self.hw.rtx.as_ref().filter(|_| self.hw.drawn)
                && let Some(mode) = life::fine_hw_sun::ReceiverMode::for_traced_frame(
                    CorePipelines::spec_of(&renderer.params()), look.sun, look.fine_sun,
                )
            {
                let cache = if mode.hybrid { &mut self.raster_receivers } else { &mut self.fine_hw_sun };
                if cache.as_ref().is_none_or(|p| !p.fits(renderer, mode)) {
                    // The app hands in the receivers with the mesh passes. They survive
                    // rebind in that set. Tools and other sun variants build on demand.
                    let warm = self.hw.pipes.as_ref().and_then(|p| p.plant_march_receivers());
                    *cache = Some(if let Some(p) = warm.filter(|p| p.fits(renderer, mode)) {
                        p.clone()
                    } else {
                        let params = renderer.params();
                        life::fine_hw_sun::FineHwSun::compile_receivers(
                            gpu, renderer.world_layout(), CorePipelines::spec_of(&params), params.wrap_z, mode,
                        )?
                    });
                }
                cache.as_ref().map(|pipes| life::fine_hw_sun::FineHw {
                    pipes, tlas: rtx.tlas(), epoch: self.hw.epoch,
                    meadow: raster.is_none() && self.fine_sun.layered_meadow()
                        && self.life.fine.is_some() && renderer.world_sun()[1] > 0.0,
                })
            } else { None };
            #[cfg(not(feature = "rtx"))]
            let fine_hw = None;
            self.life.record(gpu, encoder, renderer, world, view, size, core, layers, hw, fine_hw, look.figure_sun, look.indexed_plant_quads, look.far_cover,
                |e, i| stamp(e, [4, 5, 14, 20, 21, 22, 27][i as usize]))?;
            if mesh_samples == Some(1) && super::mesh_core::vine_feedback() {
                self.life.save_vine_feedback(encoder, &self.mesh.as_ref().unwrap().figure_tiles);
            }
        } else {
            stamp(encoder, 20);
            stamp(encoder, 14);
            stamp(encoder, 21);
            stamp(encoder, 22);
            stamp(encoder, 4);
            stamp(encoder, 27);
            stamp(encoder, 5);
        }
        if look.water {
            let samples = match mesh_samples {
                Some(n) => n,
                None => self.water_layer.ray_samples(!matches!(look.aa, Antialias::None)),
            };
            let io = super::mesh_core::water::WaterIo {
                colour: &t.colour.texture,
                final_: &t.final_.texture,
                life: &t.life.texture,
                life_drawn: look.life,
                surface: &t.surface.texture,
                depth: &t.depth.view,
                out_final: &t.final_wet.view,
                out_centre: &t.wet.view,
                write_centre: t.water_centre,
                out_water: &t.water.view,
                out_surface: &t.wet_surface.view,
                sky: &self.sky.sky_buffer,
            };
            let frame = super::mesh_core::water::WaterFrame {
                view,
                size,
                samples,
                look: look.stream.code(),
                s: renderer.params().s,
                sky_on: sky.on,
                generation: t.generation,
                screen: {
                    let p = renderer.params();
                    let f = screen_water::ScreenFrame {
                        seconds: renderer.frame_clock().seconds,
                        breeze: p.plants.map_or_else(crate::plants::Breeze::default, |m| m.breeze),
                        rain: renderer.look().rain,
                        world: [p.width, p.depth],
                        wrap_z: p.wrap_z,
                    };
                    if let Some(weather) = look.water_weather {
                        let focus_x = view.eye[0] + view.forward[0] * view.camera_focus_depth.unwrap_or(0.0);
                        let ring = f64::from(focus_x) / f64::from(p.width.max(1));
                        let (wind, rain) = self.water_weather.frame(
                            weather.inputs, &f, ring, self.water_weather_wind,
                            renderer.look().rings, self.presentation_clock.seconds(),
                        );
                        let mut rows = weather.block(&f, wind, rain);
                        if self.water_weather_wind.is_some() {
                            // Capture-only constant wind, with its transitions still eased.
                            rows[3][3] = wind;
                            rows[4] = [0.0, 1.0, 0.0, 1.0];
                            rows[5] = [0.0; 4];
                        }
                        Some(rows)
                    } else {
                        self.water_weather = Default::default();
                        look.water_screen.map(|w| w.block(&f))
                    }
                },
            };
            let mesh = if mesh_samples.is_some() { self.mesh.as_ref().and_then(|m| m.water_inputs()) } else { None };
            ensure!(mesh_samples.is_none() || mesh.is_some(), "the mesh primary drew no samples for the water to test against");
            self.water_layer.record(gpu, encoder, &mut self.mesh_pipes, world, &self.cam_group, frame, io, mesh, &|e, i| stamp(e, [6, 7, 13, 19][i as usize]))?;
            // Downstream passes read these outputs directly, preserving the dry inputs.
        } else {
            self.water_layer.release_targets();
            stamp(encoder, 19);
            stamp(encoder, 6);
            stamp(encoder, 13);
            if rebuilt || !self.water_none {
                // No water met anywhere.
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("core no water"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.water.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color { r: 1e30, g: 0.0, b: 0.0, a: 0.0 }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
        }
        stamp(encoder, 7);
        self.drew_water = look.water;
        self.pick_walks = true;
        self.targets.as_mut().unwrap().surface_jitter = temporal.as_ref().map_or([0.; 2], |(r, _)| r.jitter());
        self.water_none = !look.water;
        let t = self.targets.as_ref().unwrap();
        // SENSOR: the sensor view over the frame's colour, before the resolve and the bloom.
        if let Some(s) = self.sensor_pass.as_ref().filter(|_| sensor_on) {
            s.field(encoder, look.water);
        }
        stamp(encoder, 31);
        if let Some(s) = self.sensor_pass.as_ref().filter(|_| sensor_on) {
            s.composite(encoder, look.water);
        }
        stamp(encoder, 32);
        // SENSOR: the patch's pixels, marked by its composite, for the temporal resolves.
        let sensor_marks = self.sensor_pass.as_ref().filter(|_| sensor_on).and_then(|s| s.record());
        // TAA-2: the world's colour resolved with its history before the atmosphere; from here
        // on the camera is the centred one (the block copied over the camera's), so the sky,
        // weather, particles and bloom are drawn unjittered and never enter history.
        let centred;
        // AA-SETTINGS: the bilinear upscale takes the same slot, unjittered.
        let (view, resolved) = match temporal.as_mut() {
            Some((bring, c)) => {
                match bring {
                    Bring::Temporal(taa) => {
                        let occluder = if look.life { self.life.plant_occluder() } else { None };
                        taa.record(gpu, encoder, t.final_colour(look.water), t.final_surface(look.water),
                            occluder, sensor_marks, (look.sun, self.hardware_sun_drawn()), self.counting)?;
                    }
                    Bring::Upscale(up) => up.record(gpu, encoder, t.final_colour(look.water)),
                }
                encoder.copy_buffer_to_buffer(&self.cam_centred, 0, &self.cam_buffer, 0, CAM_BYTES);
                centred = CoreView { rays: c.rays, view_proj: c.view_proj, ..*view };
                (&centred, Some(&*bring))
            }
            None => (view, None),
        };
        let size = output_size;
        let jitter = resolved.map_or([0.; 2], |r| r.jitter());
        stamp(encoder, 28);
        let normal_resolve = if normal_sky {
            let params = renderer.params();
            // CLOUD-VOXELS: the cloud cells drawn first, for the sky pass to lay over the picture.
            let weather = renderer.look();
            let colour = &resolved.map_or(t.final_colour(look.water), |r| r.resolved()).view;
            let surface = &t.final_surface(look.water).view;
            // VIEW-DISTANCE: the clouds end where the land's haze is full, as everything does.
            let cloud_reach = self.cloud_reach(&look);
            let cloud_inputs = self.cloud_layer.record(gpu, encoder, world, view, size, jitter, &look.clouds, cloud_reach,
                [weather.cloud_cover, weather.drift, weather.storm], weather.sun, [params.width, params.height, params.depth],
                self.wrap_z, colour, surface, &self.sky.sky_buffer);
            self.sky.record_atmos(gpu, encoder, world, &self.cam_group, view, &sky, &look.clouds, cloud_reach,
                cloud_inputs, (colour, surface), resolved.and_then(|r| r.glow()).map(|g| &g.view), &params, jitter,
                resolved.is_some_and(|r| matches!(r, Bring::Temporal(_))));
            stamp(encoder, 8);
            // PARTICLE-CORE: over the sky pass's picture, before the bloom.
            let st = self.sky.targets.as_ref().unwrap();
            let dims = [self.world_size.0 as f32, self.world_size.1 as f32, self.world_size.2 as f32];
            let out = particles::ParticleTargets {
                jitter,
                lit: &st.lit.view,
                bloom_src: &st.bloom_src.view,
                surface: &t.final_surface(look.water).view,
                water: &t.water.view,
                // Changing the selected surface also invalidates particle bindings.
                generation: 2 * t.generation + u64::from(look.water),
            };
            self.particles.record(gpu, encoder, world, renderer.particle_book(), renderer.pod_book(), view, size, dims, out);
            stamp(encoder, 18);
            self.sky.record_bloom(gpu, encoder, &sky, &params, resolved.is_some_and(|r| r.glow().is_some()));
            stamp(encoder, 9);
            &self.sky.targets.as_ref().unwrap().resolve_group
        } else {
            self.particles.stats = particles::ParticleStats::default();
            if !plan_on {
                stamp(encoder, 8);
                stamp(encoder, 18);
                stamp(encoder, 9);
            }
            resolved.map_or(&t.resolve_group[usize::from(look.water)], |r| r.display())
        };
        self.drew_plan = plan_on;
        let resolve_group = if plan_on {
            let pass = self.plan_pass.get_or_insert_with(|| plan_pass::PlanPass::new(gpu));
            let sky_image = self.sky.targets.as_ref().filter(|_| normal_sky).map(|s| &s.shown);
            pass.prepare(gpu, t, &self.cam_buffer, &self.resolve_layout, sky_image, look.plan);
            pass.record_scene(encoder, look.water, size);
            let targets = pass.targets.as_ref().unwrap();
            let style = look.plan.style;
            self.plan_marks.record(gpu, encoder, view, self.world_size, self.wrap_z, t.generation,
                &t.surface.view, &targets.scene.view, style.fill_opacity,
                style.line_width * size.1 as f32 / 1080.0, style.glow_strength);
            if !normal_sky {
                stamp(encoder, 8); // model surfaces and marks replace the atmosphere
                stamp(encoder, 18);
            }
            pass.record_post(encoder, look.water, normal_sky, size);
            if !normal_sky { stamp(encoder, 9); }
            &targets.resolve
        } else {
            normal_resolve
        };
        // IMAGE-AA: with a filter on, the display resolve draws the filter's input and the
        // filter writes the picture (`render_core/image_aa.rs` says why it runs here).
        // HDR-OUTPUT: 8-bit perceptual image_aa is bypassed while writing linear Rgba16Float.
        let filter = if look.hdr.enabled {
            self.image_aa = None;
            None
        } else {
            match look.image_aa {
                image_aa::ImageAa::Off => {
                    self.image_aa = None;
                    None
                }
                _ => {
                    let f = self.image_aa.take().filter(|f| f.size == size).unwrap_or_else(|| image_aa::Filter::new(gpu, size));
                    Some(f)
                }
            }
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: filter.as_ref().map_or(&t.srgb.view, |f| &f.input),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if look.hdr.enabled { &self.resolve_hdr } else { &self.resolve });
            pass.set_bind_group(0, resolve_group, &[]);
            pass.set_bind_group(1, &self.tone_group, &[]);
            pass.draw(0..3, 0..1);
        }
        if let Some(mut f) = filter
            && let Some(encoded) = &t.srgb_encoded
        {
            let surface = t.final_surface(look.water);
            f.record(gpu, encoder, &self.image_aa_pipes, look.image_aa, &t.srgb.view, encoded, Some((&surface.view, t.size)), self.counting);
            self.image_aa = Some(f);
        }
        stamp(encoder, 10);
        self.record_cpu_us = cpu_us.each_ref().map(std::cell::Cell::get);
        if let Some(ray) = &t.ray {
            encoder.copy_buffer_to_buffer(&ray.list, 0, &self.head_read, 0, 16);
        }
        Ok(())
    }

    /// Draw a frame and wait for it: the sRGB picture (RGBA8) and each pass's GPU time.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
    ) -> Result<(Vec<u8>, Option<CoreTimes>)> {
        let mesh = matches!(look.primary, Primary::Mesh { .. });
        let mut encoder = gpu.encoder("render core");
        let frame = self.timing.begin(gpu, STAMPS);
        self.record(gpu, &mut encoder, renderer, view, look, size, frame.as_ref())?;
        if let Some(f) = frame {
            self.timing.finish(&mut encoder, f);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
        self.timing.retire();
        gpu.check_alive()?;
        let refined = if mesh {
            0
        } else {
            let slice = self.head_read.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            gpu.wait(None, std::time::Duration::from_secs(10))?;
            let n = {
                let bytes = slice
                    .get_mapped_range()
                    .map_err(|e| anyhow::anyhow!("refine count: {e:?}"))?;
                u32::from_le_bytes(bytes[12..16].try_into().unwrap())
            };
            self.head_read.unmap();
            n
        };
        let (water_listed, water_tiles) = if self.drew_water { self.water_layer.listed(gpu)? } else { (0, 0) };
        let period = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        let parts = self.particles.stats;
        let times = self.timing.stamps().map(|t| CoreTimes { water_tiles, ..CoreTimes::from_stamps(&t, period, mesh, refined, water_listed, parts) });
        let rgba = super::headless::read_texture(gpu, &self.targets.as_ref().unwrap().srgb.texture)?;
        Ok((rgba, times))
    }
}

impl RenderCore {
    /// The surface output read back (`[cell, info, depth bits, emission]` a pixel, rows top to
    /// bottom): what a picking tool asks for the cell under the cursor.
    /// SENSOR: what the last frame's sensor view recorded and drew, and what it holds (waits
    /// on the device; an error while the sensor is off).
    pub fn sensor_counts(&self, gpu: &Gpu) -> Result<sensor::SensorCounts> {
        self.sensor_pass.as_ref().context("the sensor view has not drawn")?.read_counts(gpu)
    }

    pub fn read_surface(&self, gpu: &Gpu) -> Result<Vec<[u32; 4]>> {
        let t = self.targets.as_ref().context("nothing drawn yet")?;
        let (w, h) = t.size;
        let row = (u64::from(w) * 16).next_multiple_of(256);
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core surface readback"),
            size: row * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("core surface readback");
        encoder.copy_texture_to_buffer(
            t.final_surface(self.drew_water).texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
        let bytes = slice
            .get_mapped_range()
            .map_err(|e| anyhow::anyhow!("surface readback: {e:?}"))?;
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            let r = &bytes[y * row as usize..y * row as usize + w as usize * 16];
            for px in r.chunks_exact(16) {
                let word = |i: usize| u32::from_le_bytes(px[4 * i..4 * i + 4].try_into().unwrap());
                out.push([word(0), word(1), word(2), word(3)]);
            }
        }
        drop(bytes);
        buffer.unmap();
        if t.output_size != t.size {
            let jitter = t.surface_jitter;
            let mut expanded = Vec::with_capacity(t.output_size.0 as usize * t.output_size.1 as usize);
            for y in 0..t.output_size.1 {
                for x in 0..t.output_size.0 {
                    let (sx, sy) = temporal::sample_at((x, y), t.output_size, t.size, jitter);
                    expanded.push(out[(sy * w + sx) as usize]);
                }
            }
            return Ok(expanded);
        }
        Ok(out)
    }

    /// The scene texture and texel answering a pick on the last submitted output grid.
    pub fn surface_texel(&self, pixel: (u32, u32)) -> Option<(&wgpu::Texture, (u32, u32))> {
        let t = self.targets.as_ref()?;
        if pixel.0 >= t.output_size.0 || pixel.1 >= t.output_size.1 { return None; }
        let jitter = t.surface_jitter;
        let at = temporal::sample_at(pixel, t.output_size, t.size, jitter);
        Some((&t.final_surface(self.drew_water).texture, at))
    }

    /// One pixel of the surface output, `(x, y)` from the top left of the last drawn
    /// picture (`[cell, info, depth bits, 0]`), or `None` off it: the free camera's picking
    /// under the cursor, one texel read back rather than the whole picture (RC-GODOT).
    pub fn read_surface_at(&self, gpu: &Gpu, x: u32, y: u32) -> Result<Option<[u32; 4]>> {
        let t = self.targets.as_ref().context("nothing drawn yet")?;
        let Some((_, at)) = self.surface_texel((x, y)) else { return Ok(None) };
        let encoder = gpu.encoder("core surface texel");
        read_texel(gpu, encoder, &t.final_surface(self.drew_water).texture, at).map(Some)
    }

    /// PICK-GROUND (the owner, 2026-12-07: a click on grass, moss or a building picks the
    /// ground under it): record into `encoder` the texel a pick at picture pixel `pixel` of
    /// the last recorded frame answers, and name it for a copy after it (`None` off the
    /// picture or before a frame). It is the surface output's
    /// own texel ([`Self::surface_texel`]) except where a fine model that follows no figure
    /// drew the pixel (ground cover, a building, a fine plant; the composite writes kind 3
    /// with a figure word of all ones there, which names nothing): there it is what the
    /// pixel's centre ray meets under the model, cell, face, kind, material and view depth as
    /// the primary writes bare ground (`shaders/rcore.wgsl`'s `pickGround`). One thread; the
    /// picture's targets are only read, so the picture is the same.
    ///
    /// PICK-GROUND2: the walk needs the world the shown frame was drawn from. Between a new
    /// renderer taking the core ([`Self::rebind`]: a world loaded, its old volume destroyed)
    /// and the core's next frame, or while the renderer has finished no frame, it is not
    /// there: the pick is then the surface texel itself, recorded nothing, as before
    /// PICK-GROUND (a plain pixel picks as it always did; a fine model that follows no
    /// figure picks nothing until the next frame).
    pub fn record_pick(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, renderer: &VoxelRenderer, pixel: (u32, u32)) -> Option<(&wgpu::Texture, (u32, u32))> {
        let (surface, at) = self.surface_texel(pixel)?;
        let Some((_, world)) = renderer.world_inputs().filter(|_| self.pick_walks) else { return Some((surface, at)) };
        let t = self.targets.as_ref()?;
        let pick = &self.pick;
        let mut groups = pick.groups.lock().unwrap_or_else(|e| e.into_inner());
        if groups.as_ref().is_none_or(|(g, _)| *g != t.generation) {
            let make = |s: &Image| group(gpu, "core pick", &pick.layout, &[
                (60, wgpu::BindingResource::TextureView(&s.view)),
                (61, wgpu::BindingResource::TextureView(&pick.out.view)),
                (62, wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &pick.at, offset: 0, size: wgpu::BufferSize::new(16) })),
            ]);
            *groups = Some((t.generation, [make(&t.surface), make(&t.wet_surface)]));
        }
        let slot = pick.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % Pick::SLOTS;
        let offset = u64::from(slot) * Pick::STRIDE;
        // The texel read and the pixel whose centre ray the camera block maps now (after a
        // temporal resolve the centred camera's, on the output grid).
        let words = [at.0, at.1, pixel.0, pixel.1];
        gpu.queue.write_buffer(&pick.at, offset, bytemuck::cast_slice(&words));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core pick"), timestamp_writes: None });
            pass.set_pipeline(&pick.pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            let groups = &groups.as_ref().expect("made above").1;
            pass.set_bind_group(2, &groups[usize::from(self.drew_water)], &[offset as u32]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        Some((&self.pick.out.texture, (0, 0)))
    }

    /// PICK-GROUND: [`Self::record_pick`]'s texel at picture pixel `(x, y)`, waited for (the
    /// tools' read; `None` off the picture).
    pub fn read_pick_at(&self, gpu: &Gpu, renderer: &VoxelRenderer, x: u32, y: u32) -> Result<Option<[u32; 4]>> {
        ensure!(self.targets.is_some(), "nothing drawn yet");
        let mut encoder = gpu.encoder("core pick texel");
        let Some((texture, at)) = self.record_pick(gpu, &mut encoder, renderer, (x, y)) else { return Ok(None) };
        read_texel(gpu, encoder, texture, at).map(Some)
    }
}

/// APP-FRAME: a frame recorded for an asynchronous read-back (the app's free camera). The
/// caller records the bricks' patch and the frame into its own encoder, copies
/// [`RenderCore::resolved`] out with it and submits; nothing here waits on the GPU.
impl RenderCore {
    /// The sRGB picture (RGBA8, `COPY_SRC`) the last recorded frame resolves into.
    pub fn resolved(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|t| &t.srgb.texture)
    }

    /// The surface output's texture (rgba32u, the last drawn size), for a pick read back
    /// asynchronously in a frame's own submission (ASTRA D4: [`super::TexelProbe`]).
    pub fn surface_texture(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|t| &t.final_surface(self.drew_water).texture)
    }

    /// Record the rebuild of the bricks under `tiles` (`None`: the whole world) into
    /// `encoder`, after the cells they hold were uploaded (queue order carries it). Too many
    /// tiles rebuild everything.
    pub fn record_tiles(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, tiles: Option<&[TileBox]>) {
        self.record_tiles_with(gpu, encoder, tiles, TerrainChange::Unknown);
    }

    /// [`Self::record_tiles`], told what the terrain did under the tiles (DIG-PATH): the
    /// slicer's sky fan is recast only over the cones of `terrain`'s boxes, or not at all
    /// when only water or life moved. A whole rebuild (`tiles` `None`, or too many) still
    /// takes `terrain` at its word.
    pub fn record_tiles_with(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, tiles: Option<&[TileBox]>, terrain: TerrainChange<'_>) {
        self.record_tiles_typed(gpu, encoder, tiles, terrain, MeshMark::Under);
    }

    /// [`Self::record_tiles_with`], told what the meshes owe (RB-UNTANGLE, Astra flaw 4): the
    /// bricks and the water under `tiles` are rebuilt as there, but only `mesh` marks the
    /// meshes stale. A tile whose cells changed only in water or appearance never sends the
    /// mesh primary back to its classes, however many tiles there are.
    pub fn record_tiles_typed(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, tiles: Option<&[TileBox]>, terrain: TerrainChange<'_>, mesh: MeshMark<'_>) {
        if tiles.is_none() { self.drop_temporal(); }
        let all = [((0, 0, 0), self.bricks.dims1)];
        let regions = tiles.and_then(|t| self.tile_regions(t));
        match mesh {
            MeshMark::Under => self.mesh_stale_under(if regions.is_some() { tiles } else { None }),
            MeshMark::Tiles(t) => self.mesh_stale_under(Some(t)),
            MeshMark::All => self.mesh_stale_under(None),
            MeshMark::Nothing => {}
        }
        match regions {
            Some(regions) => {
                if !regions.is_empty() {
                    if let Some(t) = tiles {
                        self.water_layer.mark_tiles(t);
                    }
                    self.terrain_moved(terrain);
                }
                self.encode_patch(gpu, encoder, &regions)
            }
            None => {
                self.water_layer.mark_stale();
                self.terrain_moved(terrain);
                self.encode_patch(gpu, encoder, &all)
            }
        }
    }

    /// **RENDER-FEED: what the GPU world's columns tell the core** (RF-SWITCH, the plan's §4.4):
    /// the water surfaces over `water` are rebuilt (`None`: all of them, `mark_stale`), and the
    /// slicer's sky fan follows `terrain` as a patch's would. The bricks are not touched: the
    /// GPU world's own hierarchy pass rebuilds them (`WorldFeed::record_hierarchy`, over
    /// [`Self::bricks`]), and the meshes are the pack thread's.
    pub fn feed_columns(&mut self, water: Option<&[TileBox]>, terrain: TerrainChange<'_>) {
        match water {
            None => self.water_layer.mark_stale(),
            Some([]) => {}
            Some(tiles) => self.water_layer.mark_tiles(tiles),
        }
        self.terrain_moved(terrain);
    }

    /// **The one place a terrain change reaches what follows the terrain**: the slicer's sky
    /// fan (SKY-CUT, DIG-PATH) and the cached sun map's plant casters, whose burial reads the
    /// cells (a dig can uncover a plant). Every path that changes the cells calls it: a waited
    /// patch ([`Self::patch`]), a recorded one ([`Self::record_tiles_typed`]) and the GPU
    /// world's columns ([`Self::feed_columns`]).
    fn terrain_moved(&mut self, terrain: TerrainChange<'_>) {
        // An edit changes coverage and can cast a shadow beyond the dirty cells.
        if !matches!(terrain, TerrainChange::None | TerrainChange::Cells([]))
            && let Some(taa) = &mut self.temporal
        {
            taa.invalidate_scene();
        }
        match terrain {
            TerrainChange::Unknown => self.sky_cut.invalidate(),
            TerrainChange::None => {}
            TerrainChange::Cells(boxes) => self.sky_cut.invalidate_cells(boxes),
        }
        if !matches!(terrain, TerrainChange::None | TerrainChange::Cells([]))
            && let Some(c) = &mut self.shadow_cache
        {
            c.invalidate(terrain, self.world_size, self.wrap_z);
        }
    }

    /// RB-UNTANGLE-4: **one frame's share of the meshes made off the presenter**
    /// ([`super::mesh_core::MeshPrep`]) from `cells`, **staged, never shown here**: a whole
    /// world's install begun (it supersedes what was staged), the classes `cells` give `boxes`
    /// worked out, the chunk meshes (the groups that fit and an oversized one alike) queued, then
    /// up to `budget` quads written. Everything staged is shown at once by
    /// [`Self::commit_meshes`], in the frame its texels go up. `None` when the meshes are not
    /// built yet (their first build classes `cells` whole) or owe a whole reclass already.
    pub fn install_meshes(&mut self, gpu: &Gpu, cells: &[crate::voxel::VoxelTexel], work: MeshWork) -> Result<Option<MeshInstalled>> {
        if matches!(self.mesh_stale, MeshStale::All) {
            return Ok(None);
        }
        let Some(mesh) = self.mesh.as_mut() else { return Ok(None) };
        let cells: &[[u8; 4]] = bytemuck::cast_slice(cells);
        let mut out = MeshInstalled::default();
        if let Some(w) = work.whole {
            mesh.stage_whole(gpu, w)?;
        }
        mesh.stage_classes(cells, &work.boxes)?;
        for group in work.now {
            mesh.stage_meshes(group);
        }
        if let Some(g) = work.staged {
            mesh.stage_meshes(g);
        }
        if mesh.staging() {
            let step = mesh.step_pending(gpu, work.budget.max(1))?;
            out.staged_quads = step.quads;
            out.no_room = step.no_room;
        }
        out.staging = mesh.staging();
        Ok(Some(out))
    }

    /// RB-UNTANGLE-4: **the flip**: everything [`Self::install_meshes`] staged shown at once
    /// (meshes, classes, the slice caps rebuilt), when all of it is written; `None` otherwise.
    pub fn commit_meshes(&mut self) -> Option<super::mesh_core::Remesh> {
        self.mesh.as_mut().and_then(|m| m.flip_pending())
    }

    /// RB-UNTANGLE-4: whether everything staged is written (the flip may come).
    pub fn meshes_ready(&self) -> bool {
        self.mesh.as_ref().is_some_and(|m| m.pending_ready())
    }

    /// RB-UNTANGLE-4: what is staged given up (whole meshes are coming instead).
    pub fn abandon_meshes(&mut self) {
        if let Some(m) = self.mesh.as_mut() {
            m.abandon_pending();
        }
    }

    /// RB-UNTANGLE-4 (pre-split, Astra): **the renderer was replaced** (a detail zoom): the
    /// bricks are built from the new renderer's volume from now on, never the destroyed one's.
    /// The caller rebuilds them whole at the next upload.
    ///
    /// RB-UNTANGLE-5 (Astra P2): every resource the core holds of a renderer is bound afresh
    /// here; the rest it takes from the renderer each frame:
    /// - the bricks' build group (the volume) and the mesh primary's volume: rebound;
    /// - the animal pass's model cells (`Life::fig_data`) and its projection numbers: rebound
    ///   ([`life::Life::rebind`]);
    /// - per frame, never held: the world group ([`VoxelRenderer::world_inputs`]: every pass,
    ///   the sky cut and the hardware sun's probe), the figures and the plant pass's buffers
    ///   ([`VoxelRenderer::life_inputs`]: the plant groups are made each frame or cached by
    ///   buffer identity), the fine pass's data, the particle book, the clock and the look;
    /// - layouts and pipelines: the world layout is shared by its entries on the device
    ///   ([`CorePipelines::fits`]), so a renderer of the same world and switches matches them.
    pub fn rebind(&mut self, gpu: &Gpu, renderer: &VoxelRenderer) {
        // PICK-GROUND2: the shown frame's world is gone; picks read the surface alone until
        // the next frame.
        self.pick_walks = false;
        self.temporal = None;
        self.sky.clear_atmos();
        self.shadow_cache = None;
        self.raster_cull = None;
        #[cfg(feature = "rtx")]
        {
            self.raster_receivers = None;
            self.fine_hw_sun = None;
        }
        self.bricks.build1 = group(gpu, "core bricks 1", &self.bricks.build1_layout, &[
            (0, wgpu::BindingResource::TextureView(renderer.light_volume_view())),
            (1, wgpu::BindingResource::TextureView(&self.bricks.l1.view)),
        ]);
        if let Some(m) = self.mesh.as_mut() {
            m.rebind(renderer);
        }
        self.life.rebind(gpu, renderer);
    }

    /// RB-UNTANGLE-5 (checks): the mesh primary's live pool held at what it holds, as at the
    /// device's buffer limit ([`super::mesh_core::MeshCore::hold_pool_at_limit`]): the next
    /// staged chunk finds no room. False with no meshes built yet.
    #[doc(hidden)]
    pub fn hold_mesh_pool_at_limit(&mut self) -> bool {
        self.mesh.as_mut().map(|m| m.hold_pool_at_limit()).is_some()
    }

    /// RB-UNTANGLE-4: whether the mesh primary reads `renderer`'s volume (checks).
    #[doc(hidden)]
    pub fn bound_volume_is(&self, renderer: &VoxelRenderer) -> bool {
        self.mesh.as_ref().is_none_or(|m| m.volume_is(renderer))
    }

    /// RB-UNTANGLE-3: whether the mesh primary has an install still going in over frames.
    pub fn mesh_staging(&self) -> bool {
        self.mesh.as_ref().is_some_and(|m| m.staging())
    }

    /// RB-UNTANGLE-2: whether the mesh primary's meshes are built (prepared meshes are of use).
    pub fn has_meshes(&self) -> bool {
        self.mesh.is_some()
    }

    /// [`Self::record`] with the passes' timestamps; [`Self::timed_retired`] reads them once
    /// the frame has finished, frames in the order recorded.
    pub fn record_timed(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        view: &CoreView,
        look: CoreLook,
        size: (u32, u32),
    ) -> Result<()> {
        let frame = self.timing.begin(gpu, STAMPS);
        match self.record(gpu, encoder, renderer, view, look, size, frame.as_ref()) {
            Ok(()) => {
                if let Some(f) = frame {
                    if self.drew_water {
                        self.water_layer.copy_counts(encoder, f.read_buffer(), f.aux_offset());
                    } else {
                        encoder.clear_buffer(f.read_buffer(), f.aux_offset(), Some(8));
                    }
                    self.timing.finish(encoder, f);
                }
                Ok(())
            }
            Err(e) => {
                self.timing.discard();
                Err(e)
            }
        }
    }

    /// The oldest [`Self::record_timed`] frame (drawn with the mesh primary when `mesh`) has
    /// finished: its passes' GPU times, when the device stamps them (`refined` is not read
    /// back on this path: 0; `water_listed` and `water_tiles` ride in the timing readback).
    pub fn timed_retired(&mut self, gpu: &Gpu, mesh: bool) -> Option<CoreTimes> {
        self.timing.retire();
        let period = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        let parts = self.particles.stats;
        self.timing.stamps_and_aux().map(|(t, [water_listed, water_tiles])| {
            let mut times = CoreTimes::from_stamps(&t, period, mesh, 0, water_listed, parts);
            times.water_tiles = water_tiles;
            times
        })
    }
}

#[cfg(test)]
mod tests {
    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn frame_includes_every_timed_interval_once() {
        use super::{CoreTimes, STAMP_ORDER, STAMPS};
        let mut stamps = [0; STAMPS as usize];
        for (i, stamp) in STAMP_ORDER.into_iter().enumerate() {
            stamps[stamp] = (i as u64 + 7).pow(2);
        }
        for mesh in [false, true] {
            let t = CoreTimes::from_stamps(&stamps, 0.25, mesh, 0, 0, Default::default());
            assert_eq!(t.frame(), t.span_ms[1] - t.span_ms[0]);
            assert_eq!(t.frame(), t.laps.iter().sum::<f64>());
        }
    }

    #[test]
    fn render_core_shaders_validate() {
        validate(&super::source().unwrap());
        validate(super::POST);
        validate(super::plan_pass::SOURCE);
        validate(super::BRICKS);
        validate(include_str!("../../shaders/rcore_bloom.wgsl"));
        for counted in [false, true] {
            for base in [super::image_aa::FXAA_SOURCE, super::image_aa::SMAA_SOURCE] {
                let source = super::image_aa::source(base, counted);
                // The app's filters never write storage (early stencil holds for SMAA's weights).
                assert_eq!(source.contains("atomicAdd"), counted);
                validate(&source);
            }
        }
        validate(&format!("{}\n{}", super::source().unwrap(), super::strip_imports(super::skycut::SKYCUT)));
        validate(&super::particles::source().unwrap());
        validate(&super::cloud_layer::source().unwrap());
        // WRAP-RENDER: each module the core's constants go to resolves on a torus and a ring.
        use crate::wgpu_backend::shader::assert_wrap_specialises;
        assert_wrap_specialises(&super::source().unwrap());
        assert_wrap_specialises(&format!("{}\n{}", super::source().unwrap(), super::strip_imports(super::skycut::SKYCUT)));
        assert_wrap_specialises(&super::particles::source().unwrap());
        assert_wrap_specialises(&super::cloud_layer::source().unwrap());
    }

    /// GPU-PROF: every stamp is in the GPU order once, and the laps between them cover the frame
    /// from the first stamp to the last: with stamp k written at tick 10 * (its place in the
    /// order) + its place squared, each lap is its own gap and they add up to the whole span.
    #[test]
    fn stamp_laps_partition_the_frame() {
        use super::{CoreTimes, STAMPS, STAMP_LAPS, STAMP_ORDER};
        let mut seen = [false; STAMPS as usize];
        for &k in &STAMP_ORDER {
            assert!(!seen[k], "stamp {k} twice in the order");
            seen[k] = true;
        }
        assert_eq!(STAMP_LAPS.len() + 1, STAMP_ORDER.len());
        let mut t = vec![0u64; STAMPS as usize];
        for (place, &k) in STAMP_ORDER.iter().enumerate() {
            t[k] = 1000 + 10 * place as u64 + (place * place) as u64;
        }
        // 0.5 ms a tick.
        let times = CoreTimes::from_stamps(&t, 0.5, true, 0, 0, Default::default());
        for (place, lap) in times.laps.iter().enumerate() {
            let gap = (t[STAMP_ORDER[place + 1]] - t[STAMP_ORDER[place]]) as f64 * 0.5;
            assert_eq!(*lap, gap, "lap {} ({})", place, STAMP_LAPS[place]);
        }
        assert_eq!(times.span_ms, [t[29] as f64 * 0.5, t[10] as f64 * 0.5]);
        assert_eq!(times.laps.iter().sum::<f64>(), times.span_ms[1] - times.span_ms[0]);
        // The named passes read the same stamps: the primary is everything from stamp 0 to 1.
        assert_eq!(times.primary, (t[1] - t[0]) as f64 * 0.5);
    }

    /// The camera buffers (the core's and the mesh primary's) are sized by `CAM_BYTES`; a
    /// field added to `CoreCam` must grow it, or the bind fails at draw time.
    #[test]
    fn core_cam_matches_the_shader() {
        let source = super::source().unwrap();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).unwrap();
        let (cam, _) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("CoreCam"))
            .expect("rcore.wgsl declares CoreCam");
        assert_eq!(u64::from(layouter[cam].size), super::CAM_BYTES);
    }
}

#[cfg(test)]
mod core_tests;

// SKYCUT-TESTS: the sky-cut frame bound against an f32 replay of the kernel (CPU).
#[cfg(test)]
mod skycut_bound;

impl RenderCore {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    pub fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        if let Some(mesh) = &self.mesh {
            mesh.cpu_heap_bytes(&format!("{path}.mesh"), visit);
        }
        if let MeshStale::Tiles(v) = &self.mesh_stale {
            crate::memory::vec(visit, &format!("{path}.mesh_stale"), v);
        }
    }
}
