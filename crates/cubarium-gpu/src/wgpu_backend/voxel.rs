//! Safe voxel passes with the existing CPU packing and frame-state algorithms.
#![forbid(unsafe_code)]
use super::upload::{self, UploadRing};
use super::{
    FrameSource, Gpu, PresentPass, TargetSlot,
    bloom::Bloom,
    geometry::{Figures, Plants},
    shader::{Shader, Specialization},
    sunvis::SunVisVolume,
};
use crate::voxel::*;
use anyhow::{Result, bail, ensure};
use std::collections::HashMap;

/// Diagnostics only: cap each upload buffer at `bytes` for renderers built after the
/// call (0 restores the device's `max_buffer_size`), so a small world takes the
/// split path (UPLOAD-SPLIT's parity check).
#[doc(hidden)]
pub fn set_upload_segment_cap(bytes: u64) {
    upload::set_segment_cap(bytes);
}

/// The stages that read the world inputs: the walk's and the figures' render passes, and the
/// render core's compute passes (`super::render_core`). Visibility only: the walk's picture
/// does not depend on it.
const WORLD_STAGES: wgpu::ShaderStages =
    wgpu::ShaderStages::VERTEX_FRAGMENT.union(wgpu::ShaderStages::COMPUTE);
struct Plane {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}
/// **The staging store** (UPLOAD-RING): what the next frame uploads, written by a pack and
/// copied into the frame's mapped ring slot when the frame is recorded. One store serves both
/// ring buffers ([`StagingRing`]): a frame is only ever recorded from the newest pack (a pack
/// waiting goes into the waiting buffer, and a displaced frame is recorded again only when no
/// pack came after it), and the GPU never reads the store, so no frame needs an older pack's
/// bytes. What stays per buffer is small: what it carries ([`Carried`]), its pose and curve
/// tables, its plant list.
///
/// `voxels` holds what the pack carries up — the owed bricks, or the whole volume on a full
/// upload — and gives a whole volume's room back once nothing can record it again. The roof
/// and sky planes are whole: they are the slow planes' copy ([`SlowPlanes`], keyed as one
/// buffer), written only where their keys move, and what a displaced frame's planes go up
/// from again.
///
/// `held` (UPLOAD-RING-2) is the pack a recorded, unretired frame carries once a newer pack
/// took `voxels` (swapped, not copied): if that frame is dropped, its bricks join the waiting
/// pack ([`carry_displaced`]); once it retires its bytes go.
struct Staging {
    voxels: Vec<VoxelTexel>,
    held: Vec<VoxelTexel>,
    roof: Vec<u8>,
    styles: Vec<VoxelStyle>,
    glyphs: Vec<u8>,
    sky: Vec<u8>,
    canopy: Vec<u8>,
    glow: Vec<u8>,
}
/// Walk variants to prepare. Still omits posing and emitting-plant walks;
/// frames requesting those variants use the plain walk with the same depth mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pipelines {
    #[default]
    All,
    Still,
}

/// RB-UNTANGLE-2: a renderer's staging store as last staged ([`VoxelRenderer::stored`]).
pub struct Stored<'a> {
    /// The slow planes' keys (`u64::MAX`: never written).
    pub keys: [u64; SLOW_PLANES],
    pub roof: &'a [u8],
    pub glyphs: &'a [u8],
    pub sky: &'a [u8],
    pub canopy: &'a [u8],
    pub glow: &'a [u8],
    pub styles: &'a [VoxelStyle],
    pub poses: &'a PoseTable,
    pub emit_curves: &'a [u8; MAX_STYLES],
    pub plants: Option<&'a crate::plants::PlantList>,
}

pub struct VoxelRenderer {
    closed: bool,
    timing: super::timing::Timing,
    params: VoxelParams,
    raster: Plane,
    /// False until a fixed-view draw needs its attachments. ABI stand-ins are one texel.
    strip_ready: bool,
    walk_diag: Option<super::walk_diag::WalkDiag>,
    /// WALK-SKIP: the volume's column heights, kept on the GPU, and whether the walk starts
    /// past the empty air they bound (`[render] walk_skip`; the picture is the same either way).
    walk_skip: super::walk_skip::WalkSkip,
    walk_skip_on: bool,
    backdrop: Plane,
    dummy_colour: Plane,
    dummy_depth: Plane,
    world: Vec<Plane>,
    tex_mask: u32,
    /// Bit (part * 8 + glyph) for plant glyphs whose whole front and cap atlas tile is filled.
    pub(super) solid_plant_glyphs: u32,
    vine_on: bool,
    sunvis: SunVisVolume,
    bloom: Option<Bloom>,
    figures: Figures,
    plants: Option<Plants>,
    plant_recorded: Vec<bool>,
    world_layout: wgpu::BindGroupLayout,
    /// The device it was made on ([`Gpu::id`]).
    device_id: u64,
    pipelines: Pipelines,
    sky_lift: f32,
    walk: Vec<Option<wgpu::RenderPipeline>>,
    sky_pipeline: Option<wgpu::RenderPipeline>,
    weather_pipeline: Option<wgpu::RenderPipeline>,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    present: HashMap<wgpu::TextureFormat, PresentPass>,
    present_frames: std::collections::VecDeque<Option<wgpu::TextureFormat>>,
    staging: Staging,
    /// The ring buffer whose pack left a whole volume in `staging.voxels`, while it does.
    staging_whole: Option<usize>,
    /// RB-UNTANGLE-3: **whole volumes go up in slices** ([`Self::set_sliced_whole`]): a pack
    /// carrying the whole volume waits while the frames carry it, `back_z` planes at a time
    /// into `back`, and the frame that carries its last slice copies `back` over the volume
    /// on the GPU (one copy: every frame before it draws the last complete volume, every
    /// frame from it the new one). `released`: a whole volume's store once its frame ran,
    /// for the owner to free off this thread ([`Self::take_released_volume`]).
    sliced_whole: bool,
    /// RB-UNTANGLE-4: while set ([`Self::set_hold`]), a recorded frame leaves the waiting pack
    /// waiting (it may carry a slice short of the last into the back image, nothing else).
    hold: bool,
    /// RB-UNTANGLE-4: the volume holds a complete world ([`Self::front_complete`]), and the
    /// slot of the frame that completed it first while that frame may still be dropped.
    front_complete: bool,
    front_first: Option<usize>,
    slice_bytes: u64,
    back: Option<Plane>,
    back_z: u32,
    released: Option<Vec<VoxelTexel>>,
    /// UPLOAD-RING-2: the ring buffer whose pack `staging.voxels` holds, and the one whose
    /// pack `staging.held` holds while a recorded frame still carries it.
    store_of: Option<usize>,
    held_of: Option<usize>,
    ring: StagingRing,
    slow: SlowPlanes,
    owed: BrickOwed,
    carried: Vec<Carried>,
    last_upload: usize,
    /// UPLOAD-RING: the CPU ms the last recorded frame spent writing its uploads
    /// (from taking its ring slot to handing the copies to the encoder).
    last_upload_ms: f64,
    upload_totals: (u64, u64),
    frame_uploads: Vec<(u64, u64)>,
    dirty: bool,
    raster_current: bool,
    /// RC-GODOT: record the world's uploads and nothing else (the free camera's render core
    /// reads the volume, never the walk's raster). Off by default: the walk is unchanged.
    upload_only: bool,
    staged: bool,
    pose_tables: Vec<PoseTable>,
    drawn_poses: PoseTable,
    posing: bool,
    emit_curve_tables: Vec<[u8; MAX_STYLES]>,
    drawn_emit_curves: [u8; MAX_STYLES],
    curving: bool,
    curve_gain: Vec<f32>,
    emit_cells: Vec<EmitCell>,
    /// The admitted, retiring and pending particle emitters ([`VoxelRenderer::set_particles`]).
    particles: super::render_core::particles::ParticleBook,
    /// RS-DRAW: the rimling's swarms the particle pass draws as dots.
    pods: super::render_core::pod_dots::PodBook,
    emit_scratch: Vec<[u32; 4]>,
    clock: FrameClock,
    weather: crate::weather::Weather,
    /// Day clock supplied only by a frozen-world headless capture.
    pub capture_day: Option<[f32; 3]>,
    /// YEAR-SUN: the season supplied only by a frozen-world headless capture, with
    /// `capture_day`: the drawn day's noon height (radians), the sun's size and its light.
    pub capture_year: Option<[f32; 3]>,
    /// CLOUDS: the sky's cloud cover and storm held at these (0..1 each), for a look trial or
    /// a capture: the clouds and the sky's colours follow them as they would the weather's;
    /// the rain and fog stay the world's. `None` follows the world.
    pub capture_clouds: Option<[f32; 2]>,
    /// REAL-LIGHT: the light model held at this (`None`: `[light] model`), for the lean and
    /// real pictures side by side in one capture.
    pub capture_light: Option<crate::weather::LightModel>,
    /// REAL-LIGHT: the exposure as it eases toward the light's ([`crate::weather::real_light::adapt`]).
    exposure: Option<f32>,
    weather_ease: crate::weather::WeatherEase,
    weather_at: f64,
    look: crate::weather::Look,
    fog_floor: f32,
    water_visible: bool,
    version: u64,
    redrew: bool,
    view_x: i32,
    view_y: i32,
    projection_base: i32,
    projection_height: u32,
    highlight: Option<Highlight>,
    last_done: Option<usize>,
    world_suns: [([f32; 3], Option<f32>); STAGING_RING],
    uploads: UploadRing,
    uniforms: wgpu::Buffer,
    uniform_stride: u64,
    emit_buffers: Vec<wgpu::Buffer>,
    emit_version: u64,
    emit_written: Vec<u64>,
    world_groups: Vec<[wgpu::BindGroup; 6]>,
    figure_frame: crate::figures::FigureFrame,
    /// PIC-COST: the animals the presenter left out of [`Self::figure_frame`] (out of the
    /// picture: not posed), each one's id and place, in id order ([`Self::set_unposed_figures`]).
    unposed_figures: Vec<(u64, [f32; 3])>,
    /// FINE-PREP: counts the changes of [`Self::unposed_figures`] ([`Self::unposed_version`]).
    unposed_version: u64,
    /// RESOLVE-DEFAULT: counts the changes of [`Self::figure_frame`] ([`Self::figures_version`]).
    figures_version: u64,
    figures_dropped: u64,
    /// RENDER-FEED: the planes the GPU world writes ([`Self::take_feed_planes`]); frames never
    /// upload them from the staging store.
    feed: FeedPlanes,
    /// RF-SWITCH 3: the GPU instances' emitter table, which every frame slot binds once the
    /// feed owns life ([`Self::take_feed_life`]), and its `view.w` (cap and flags).
    feed_emit: Option<wgpu::Buffer>,
    plant_light: Plane,
    resolved_light: Option<wgpu::TextureView>,
    feed_emit_view: u32,
}

/// RENDER-FEED (RF-SWITCH): which world planes the GPU-resident world
/// (`super::world_feed`) owns: the volume (composed), the roof (its kernel) and the sky plane
/// (the resident bake). A frame carries the rest of a pack as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedPlanes {
    pub volume: bool,
    pub roof: bool,
    pub sky: bool,
    /// The GPU instances' planes (RF-SWITCH 3, [`VoxelRenderer::take_feed_life`]): the canopy
    /// and glow planes and the emitter table come from `life_feed::LifeFeed`, never the pack.
    pub life: bool,
}
impl VoxelRenderer {
    /// Preview refinement: lift unbaked sky visibility toward fully open sky.
    pub fn set_sky_lift(&mut self, lift: f32) {
        let lift = lift.clamp(0.0, 1.0);
        if lift != self.sky_lift {
            self.sky_lift = lift;
            self.raster_current = false;
            self.version += 1;
        }
    }
    pub fn sky_lift(&self) -> f32 {
        self.sky_lift
    }

    pub fn set_params(&mut self, params: VoxelParams) -> Result<()> {
        let fixed = |p: &VoxelParams| {
            (
                p.s,
                p.rise,
                p.base,
                p.width,
                p.height,
                p.depth,
                p.raster_w,
                p.raster_h,
                p.lit,
                p.effects.spec_constants(p.lit),
            )
        };
        if fixed(&params) != fixed(&self.params) {
            bail!(
                "the projection, the world's extent, the lighting tier and its effect \
                 switches are fixed for a VoxelRenderer"
            );
        }
        self.params = params;
        // The look reads the palette (the founding pulse dims the sky through here).
        self.look = match self.weather_ease.current() {
            Some(e) => crate::weather::look(&e, &self.params),
            None => crate::weather::noon(&self.params),
        };
        if let Some(m) = self.capture_light {
            self.look.light_model = m;
        }
        if let Some(e) = self.exposure {
            self.look.exposure = e;
        }
        self.raster_current = false;
        self.version += 1;
        Ok(())
    }

    /// Update dynamic atmosphere moisture and rain animation tick uniforms.
    /// **Nothing is written to the GPU here.** The uniform block a frame reads is written
    /// when that frame is recorded, into that frame's own slot; writing it now would write
    /// under whatever frame the GPU is reading.
    pub fn update_weather(&mut self, atmosphere: f32, rain_tick: f32) {
        self.params.atmosphere = atmosphere;
        self.params.rain_tick = rain_tick;
        self.raster_current = false;
        self.version += 1;
    }

    /// Move the frame's clock. **Animated water means redrawing**: in the lit tier, while
    /// the last pack held water, a clock whose animation step has moved clears the redraw
    /// skip, so the water animates at its step rate between ticks (the picture changes
    /// only when the step does, so a frame at the same step is still skipped). The flat
    /// tier draws nothing from the clock and keeps its redraw skip.
    ///
    /// **The weather eases on it too** ([`VoxelRenderer::set_weather`]). The lit tier
    /// takes the eased look every frame and redraws while it changes or while the weather
    /// animates (drifting clouds, twinkling stars, rain, fog, a flash). The flat tier takes
    /// it only when the clock crosses a tick, so its redraw rate stays the tick rate
    /// whatever the sky does (its rain and flash step at the tick).
    pub fn set_clock(&mut self, clock: FrameClock) {
        let moved = clock.step != self.clock.step;
        let new_tick = clock.time.floor() != self.clock.time.floor();
        let first = self.weather_ease.current().is_none();
        let ticked = clock.time != self.clock.time;
        self.clock = clock;
        let mut redraw = moved && self.params.lit && self.water_visible;
        // A posing animal moves every frame in the lit tier; the flat tier keeps its tick
        // rate and draws the pose at the clock of the frame that redraws.
        redraw |= self.posing && self.params.lit && ticked;
        if self.params.lit || new_tick || first {
            let dt = (clock.seconds - self.weather_at) as f32;
            self.weather_at = clock.seconds;
            let mut eased =
                self.weather_ease
                    .advance(&self.weather, dt, self.params.width, clock.seconds);
            if let Some([phase, daylight, elevation]) = self.capture_day {
                eased.day_phase = phase;
                eased.daylight = daylight;
                eased.sun_elevation = elevation;
            }
            if let Some([noon, size, brightness]) = self.capture_year {
                eased.noon_elevation = noon;
                eased.sun_size = size;
                eased.sun_brightness = brightness;
            }
            if let Some([cover, storm]) = self.capture_clouds {
                eased.cloud_cover = cover.clamp(0.0, 1.0);
                eased.storm = storm.clamp(0.0, 1.0);
            }
            let mut look = crate::weather::look(&eased, &self.params);
            if let Some(m) = self.capture_light {
                look.light_model = m;
            }
            // REAL-LIGHT: the exposure eases toward the light's on the frame clock; a capture's
            // held day (whose clock jumps from still to still) takes it at once.
            let target = look.exposure;
            let e = match self.exposure {
                Some(e) if self.capture_day.is_none() => {
                    crate::weather::real_light::adapt(e, target, dt.max(0.0), self.params.real.adapt_s)
                }
                _ => target,
            };
            self.exposure = Some(e);
            look.exposure = e;
            redraw |= !look.same_picture(&self.look);
            self.look = look;
            // The plants sway on the frame clock in the lit tier, once a tick in the flat
            // tier (its redraw rate), and redraw while a tip moves or a cell changes size.
            if let Some(p) = &mut self.plants {
                redraw |= p.set_clock(clock.seconds, self.look.rain);
            }
        }
        if redraw {
            self.raster_current = false;
            self.version += 1;
        }
    }

    /// The weather to draw from now on: the world's (`WeatherView`, once a tick) or a
    /// preview's (every frame). Nothing changes until the next [`VoxelRenderer::set_clock`]
    /// eases toward it.
    pub fn set_weather(&mut self, weather: crate::weather::Weather) {
        self.weather = weather;
    }

    /// Where the ground fog lies: its floor, voxels up (the low ground: the sink takes a
    /// low percentile of the terrain's column tops). The picture moves only while there
    /// is fog.
    pub fn set_fog_floor(&mut self, y: f32) {
        if y != self.fog_floor {
            self.fog_floor = y;
            if self.look.fog > 0.0 {
                self.raster_current = false;
                self.version += 1;
            }
        }
    }

    /// The look the next frame draws.
    #[cfg(test)]
    pub(crate) fn force_look_for_test(&mut self, look: crate::weather::Look) {
        self.look = look;
        self.raster_current = false;
    }

    pub fn look(&self) -> crate::weather::Look {
        self.look
    }

    /// The frame's clock as [`VoxelRenderer::set_clock`] last set it (WATER-V2's ripples drift
    /// on its seconds).
    pub fn frame_clock(&self) -> crate::voxel::FrameClock {
        self.clock
    }

    /// The ground fog's floor, voxels up ([`VoxelRenderer::set_fog_floor`]).
    pub fn fog_floor(&self) -> f32 {
        self.fog_floor
    }

    /// The unit direction toward the sun (the moon at night) this frame draws with, zero
    /// for none: `sunK`, moved by the day clock through [`VoxelRenderer::set_clock`]. The
    /// one sun path: anything keyed on the sun (shadows, volumetric light) reads this.
    pub fn sun_direction(&self) -> [f32; 3] {
        self.look.sun
    }

    /// Each emission curve's gain from this frame on, by curve index (`gains[0]` is
    /// ignored: curve 0 is always 1): what a style slot following that curve
    /// ([`VoxelStaging::emit_curves`]) draws its emissive colour times — the glowcap
    /// candle. A change redraws the lit tier while the drawn pack has a slot on a curve.
    pub fn set_emit_gains(&mut self, gains: &[f32]) {
        if gains != self.curve_gain.as_slice() {
            self.curve_gain.clear();
            self.curve_gain.extend_from_slice(gains);
            if self.params.lit && self.curving {
                self.raster_current = false;
                self.version += 1;
            }
        }
    }

    /// This frame's emitting cells (GLOW-EASE, [`EmitCell`]): each draws its own colour and
    /// on share instead of its style's emission, from this frame on, until the next call.
    /// A change redraws the lit tier. An empty list draws every emitter from its style.
    pub fn set_emit_cells(&mut self, cells: &[EmitCell]) {
        if cells != self.emit_cells.as_slice() {
            self.emit_cells.clear();
            self.emit_cells.extend_from_slice(cells);
            self.emit_version += 1;
            if self.params.lit {
                self.raster_current = false;
                self.version += 1;
            }
        }
    }

    /// This frame's particle packet (RENDER-FX-PLAN §3): the complete emitter set, sorted by id,
    /// and every path it references. The free camera's render core draws them; the walk never
    /// does. An emitter left out retires (its births stop, its particles finish their life).
    pub fn set_particles(&mut self, packet: &crate::particles::Packet) {
        self.particles.take(packet);
    }

    /// Bumps when a drawn particle (or RS-DRAW: a swarm's dot) can have moved; idle when none
    /// are live.
    pub fn particle_revision(&self) -> u64 {
        self.particles.revision().wrapping_add(self.pods.revision())
    }

    /// RS-DRAW: this frame's rimling swarms, where the presenter puts them
    /// ([`crate::particles::Pod`]); the free camera's render core draws their dots.
    pub fn set_pods(&mut self, pods: &[crate::particles::Pod]) {
        self.pods.take(pods);
    }

    /// RS-DRAW: the swarms' drawing knobs (`[particles.rimling]`).
    pub fn set_pod_look(&mut self, look: super::render_core::pod_dots::PodLook) {
        self.pods.set_look(look);
    }

    /// RS-DRAW: the swarms the render core draws.
    pub fn pod_book(&self) -> &super::render_core::pod_dots::PodBook {
        &self.pods
    }

    /// The particles' knobs (`[particles]`): the budget from the next packet on, the drawing
    /// from the next frame.
    pub fn set_particle_look(&mut self, look: super::render_core::particles::ParticleLook) {
        self.particles.set_look(look);
    }

    /// The particle state the render core draws from.
    pub fn particle_book(&self) -> &super::render_core::particles::ParticleBook {
        &self.particles
    }

    /// The particle state, to swap in another (a capture comparing presenters side by side keeps
    /// one book per arm, so each arm's admission and budget run on their own).
    pub fn particle_book_mut(&mut self) -> &mut super::render_core::particles::ParticleBook {
        &mut self.particles
    }

    /// Turn the picture round the ring by `x` raster columns: what was drawn at column `x`
    /// is drawn at column 0. The camera's pan, in whole pixels; 0 is the strip as it always
    /// was. A change redraws.
    pub fn set_view_x(&mut self, x: i32) {
        let rw = (self.params.width * self.params.s) as i32;
        let x = if rw > 0 { x.rem_euclid(rw) } else { 0 };
        if x != self.view_x {
            self.view_x = x;
            self.raster_current = false;
            self.version += 1;
        }
    }

    /// Retain the current atmosphere while replacing projection-dependent resources.
    pub fn inherit_atmosphere(&mut self, old: &Self) {
        self.weather = old.weather;
        self.weather_ease = old.weather_ease.clone();
        self.weather_at = old.weather_at;
        self.clock = old.clock;
        self.look = old.look;
        self.fog_floor = old.fog_floor;
        self.curve_gain.clone_from(&old.curve_gain);
        self.set_emit_cells(&old.emit_cells);
    }

    /// Vertical camera origin. Whole-voxel steps preserve bloom grid alignment;
    /// the viewer supplies the remaining smooth pixel offset.
    pub fn set_view_y(&mut self, y: i32, full_height: u32) {
        let y = y.div_euclid(self.params.s as i32) * self.params.s as i32;
        self.projection_height = full_height;
        if y != self.view_y {
            self.view_y = y;
            self.params.base = self.projection_base - y;
            self.raster_current = false;
            self.version += 1;
        }
    }

    pub fn view_y(&self) -> i32 {
        self.view_y
    }

    /// The view's turn round the ring ([`VoxelRenderer::set_view_x`]).
    pub fn view_x(&self) -> i32 {
        self.view_x
    }

    /// Draw one animal's cells leaning toward white (`None`: no highlight). A change
    /// redraws.
    pub fn set_highlight(&mut self, highlight: Option<Highlight>) {
        if highlight != self.highlight {
            self.highlight = highlight;
            self.raster_current = false;
            self.version += 1;
        }
    }

    /// Whether the world last staged holds any free water: the lit tier redraws on its
    /// clock only while it does.
    pub fn set_water_visible(&mut self, visible: bool) {
        self.water_visible = visible;
    }

    /// The light shafts' sun-visibility volume ([`crate::sunvis::SunVisVolume`]): whether
    /// it takes new data now, and how many bytes.
    pub fn sunvis_accepts(&self) -> Option<usize> {
        self.sunvis.accepts().then(|| self.sunvis.bytes())
    }

    /// New sun-visibility data (the bake fading out in red, in green the one fading in),
    /// starting at `fade`. False when refused ([`VoxelRenderer::sunvis_accepts`]).
    pub fn put_sunvis(&mut self, rg: &[u8], fade: f32) -> bool {
        let put = self.sunvis.put(rg, fade);
        if put {
            self.raster_current = false;
            self.version += 1;
        }
        put
    }

    /// Move the volume's fade; the picture redraws when the step shows.
    pub fn set_sunvis_fade(&mut self, fade: f32) {
        if self.sunvis.set_fade(fade) {
            self.raster_current = false;
            self.version += 1;
        }
    }

    /// Whether a pack has a staging buffer to go into. False while every one of them is
    /// being read by a frame that has not retired — the caller keeps the world owed and
    /// packs it next tick rather than doing the work and throwing it away.
    pub fn can_stage(&self) -> bool {
        self.ring.for_pack().is_some() && !self.slicing()
    }

    /// RB-UNTANGLE-3: carry whole volumes up in slices across frames into a back image,
    /// flipped onto the volume in one GPU copy once complete ([`Self::slicing`]), instead of
    /// in one frame. Costs a second volume image on the GPU. Off by default, and always off
    /// once the GPU world owns the volume ([`Self::take_feed_planes`]): nothing goes up.
    pub fn set_sliced_whole(&mut self, on: bool) {
        let on = on && !self.feed.volume;
        self.sliced_whole = on;
        if !on {
            self.back = None;
            self.back_z = 0;
        }
    }

    /// RB-UNTANGLE-3: the volume's planes (z) one frame carries of a whole volume going up in
    /// slices: as many as fit [`SLICE_BYTES`] (at least one). A volume that fits whole goes in
    /// one frame as before.
    pub fn slice_planes(&self) -> u32 {
        let plane = u64::from(self.params.width) * u64::from(self.params.height) * 4;
        u32::try_from(self.slice_bytes / plane.max(1)).unwrap_or(u32::MAX).max(1)
    }

    /// RB-UNTANGLE-3: the bytes of volume one frame carries while a whole volume goes up in
    /// slices (tests and diagnostics; [`SLICE_BYTES`] otherwise).
    pub fn set_slice_bytes(&mut self, bytes: u64) {
        self.slice_bytes = bytes.max(1);
    }

    /// RB-UNTANGLE-3: whether a whole volume is going up in slices: the waiting pack carries
    /// the whole volume, sliced uploads are on and the volume takes more than one slice.
    /// Meanwhile nothing new is staged ([`Self::can_stage`]) and the frames draw the last
    /// complete volume; the waiting pack stays waiting ([`Self::waiting_carried`]) until the
    /// frame that carries its last slice.
    pub fn slicing(&self) -> bool {
        self.sliced_whole
            && self.dirty
            && self.slice_planes() < self.params.depth
            && self.ring.waiting().is_some_and(|i| self.carried[i].full)
    }

    /// RB-UNTANGLE-4: **hold the waiting pack** (the free camera's next version is still being
    /// staged): frames recorded while set never take it; they carry the slices of a whole
    /// volume up to, never including, its last (the flip). Off by default.
    pub fn set_hold(&mut self, on: bool) {
        self.hold = on;
    }

    /// RB-UNTANGLE-4: whether a frame recorded under [`Self::set_hold`] would carry anything:
    /// a slice of a whole volume short of its last.
    pub fn held_frame_carries(&self) -> bool {
        self.slicing() && self.back_z.min(self.params.depth) + self.slice_planes() < self.params.depth
    }

    /// RB-UNTANGLE-4: **the volume holds a complete world**: a frame has carried a whole
    /// volume up (in one piece, or its last slice and the flip). A fresh renderer's frames
    /// before it show no world and are never handed over.
    pub fn front_complete(&self) -> bool {
        self.front_complete
    }

    /// RB-UNTANGLE-4: the waiting pack is a whole volume the staging store holds (a newer
    /// pack's bricks can be written over it there: [`crate::voxel::apply_upload`]).
    pub fn store_holds_waiting_whole(&self) -> bool {
        self.ring.waiting().is_some_and(|i| self.carried[i].full && self.staging_whole == Some(i))
            && self.staging.voxels.len() >= self.params.voxel_count()
    }

    /// RB-UNTANGLE-4 (Astra P1.3): whether staging `extra` more changed bricks over what the
    /// images still lack would send the whole volume ([`crate::voxel::write_upload`], a copy of
    /// it here): the owed bricks and these past a quarter, or the whole volume owed.
    pub fn bricks_would_go_whole(&self, extra: usize) -> bool {
        self.owed.full() || crate::voxel::bricks_go_whole(self.owed.list().len() + extra, self.owed.bricks(), self.params.voxel_count())
    }

    /// RB-UNTANGLE-3: how far the whole volume going up in slices has got: planes carried, of
    /// the depth.
    pub fn slicing_progress(&self) -> (u32, u32) {
        (self.back_z, self.params.depth)
    }

    /// RB-UNTANGLE-3: a whole volume's staging store its frame no longer needs, once sliced
    /// uploads are on ([`Self::set_sliced_whole`]): the caller frees it (or reuses it) off the
    /// presenting thread.
    pub fn take_released_volume(&mut self) -> Option<Vec<VoxelTexel>> {
        self.released.take()
    }

    /// **WALK-SKIP** (`[render] walk_skip`): start each pixel's walk past the empty air in
    /// front of the first cell its ray can meet, or at slab 0. The same picture either way;
    /// only the walk's cost differs. `CUBARIUM_WALK_SKIP=0|1` wins over this (diagnostics).
    pub fn set_walk_skip(&mut self, on: bool) {
        let on = super::walk_skip::env_override().unwrap_or(on);
        if self.walk_skip_on != on {
            self.walk_skip_on = on;
            self.raster_current = false;
        }
    }

    pub fn walk_skip(&self) -> bool {
        self.walk_skip_on
    }

    /// The skip map as the GPU holds it (tests and diagnostics; waits for the device).
    pub fn read_walk_skip_map(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        self.walk_skip.read_map(gpu)
    }

    /// RC-GODOT: while on, a recorded frame carries the world's uploads and draws nothing
    /// (no sky, walk, plants, figures, weather or bloom): what the free camera's render core
    /// needs to stay current. Turning it off redraws the walk's raster on the next frame.
    pub fn set_upload_only(&mut self, on: bool) {
        if self.upload_only != on {
            self.upload_only = on;
            self.raster_current = false;
        }
    }

    pub fn retire_frame(&mut self) {
        self.timing.retire();
        self.present_frames.pop_front();
        if let Some(frame) = self.ring.retire() {
            // A whole volume nothing can record again (its frame ran, and no pack is
            // waiting to be recorded from the store) gives its room back.
            if frame.staging.is_some()
                && frame.staging == self.staging_whole
                && !self.ring.for_pack_waiting()
            {
                let v = std::mem::take(&mut self.staging.voxels);
                if self.sliced_whole {
                    self.released = Some(v);
                }
                self.staging_whole = None;
            }
            // Nothing can drop this frame any more: the pack it carried need not be held.
            if frame.staging.is_some() && frame.staging == self.held_of {
                self.release_held();
            }
            self.uploads.retire();
            self.figures.retired(frame.slot);
            if self.plant_recorded[frame.slot] {
                if let Some(pl) = &mut self.plants {
                    pl.frame_retired();
                }
                self.plant_recorded[frame.slot] = false;
                self.frame_uploads[frame.slot] = (0, 0);
            }
            self.last_done = Some(frame.slot);
            self.sunvis.retired(frame.slot);
            // RB-UNTANGLE-4: the frame that completed the volume ran: complete for good.
            if self.front_first == Some(frame.slot) {
                self.front_first = None;
            }
        }
    }

    /// The newest recorded frame was displaced before it was ever submitted. Its buffer
    /// comes back and its upload is owed again — without this the world it carried would
    /// never reach the GPU, because recording cleared the dirty flag.
    pub fn discard_frame(&mut self) {
        self.timing.discard();
        // RB-UNTANGLE-3: a slice it carried may never run: the whole volume starts again.
        self.back_z = 0;
        // Its map pass never ran, nor perhaps its copies: rebuild the whole map next frame.
        self.walk_skip.invalidate();
        if let Some(Some(format)) = self.present_frames.pop_back() {
            if let Some(p) = self.present.get(&format) {
                p.discarded();
            }
        }
        self.raster_current = false;
        let frame = self.ring.discard();
        // RB-UNTANGLE-4: the frame that would have completed the volume never runs.
        if let Some(f) = frame
            && self.front_first == Some(f.slot)
        {
            self.front_first = None;
            self.front_complete = false;
        }
        if let Some(f) = frame {
            if self.plant_recorded[f.slot] {
                if let Some(pl) = &mut self.plants {
                    pl.frame_discarded();
                }
                self.plant_recorded[f.slot] = false;
            }
            self.uploads.discard_slot(f.slot);
            self.figures.discarded(f.slot);
            self.emit_written[f.slot] = u64::MAX;
            if let Some(p) = &mut self.plants {
                p.discarded(f.slot);
            }
            self.sunvis.discarded(f.slot);
            let (bytes, batches) = std::mem::take(&mut self.frame_uploads[f.slot]);
            self.upload_totals.0 -= bytes;
            self.upload_totals.1 -= batches;
        }
        if let Some(frame) = frame
            && frame.staging.is_some()
        {
            self.dirty = true;
            // Its slow planes never reached the images either, nor its bricks.
            self.slow.forget_images();
            let i = frame.staging.expect("checked above");
            self.owed.returned(&self.carried[i]);
            // A newer pack waits (the dropped frame's pack is held, not in the store): the
            // next frame carries the dropped frame's bricks too, from the pack that wrote them.
            if self.held_of == Some(i) {
                if let Some(j) = self.ring.waiting() {
                    let p = self.params;
                    let (held, carried) = (&mut self.staging.held, &mut self.carried);
                    let displaced = carried[i].clone();
                    carry_displaced(held, &displaced, &mut self.staging.voxels, &mut carried[j], p.width, p.height, p.depth);
                    if self.carried[j].full {
                        self.staging_whole = Some(j);
                    }
                    let (copy, boxes) = self.slow.would_upload_regions(STORE);
                    self.last_upload = image_upload_bytes(&p, &self.carried[j], copy, &boxes);
                }
                self.release_held();
            }
            // Its upload never ran, so the raster is not what that frame would have made
            // it: the next frame must draw the world again.
            self.raster_current = false;
        }
    }

    /// What the last pack will upload when its frame runs, bytes.
    pub fn last_upload_bytes(&self) -> usize {
        self.last_upload
    }

    /// UPLOAD-RING: the CPU ms the last recorded frame spent writing its uploads into
    /// mapped memory (diagnostics).
    pub fn last_upload_ms(&self) -> f64 {
        self.last_upload_ms
    }

    /// Cumulative image-upload bytes and staged batches recorded for submission.
    /// Overwritten packs and discarded records contribute nothing. Uniforms and model
    /// buffers are separate, as in [`Self::last_upload_bytes`].
    pub fn upload_totals(&self) -> (u64, u64) {
        self.upload_totals
    }

    /// Whether the last recorded frame redrew the world raster.
    pub fn redrew_last(&self) -> bool {
        self.redrew
    }

    /// What a frame recorded now would show. See [`VoxelRenderer::version`].
    pub fn content_version(&self) -> u64 {
        self.version
    }

    /// Frames recorded and not yet retired.
    pub fn frames_in_flight(&self) -> usize {
        self.ring.in_flight()
    }

    pub fn plant_stats(&self) -> Option<crate::plants::PlantStats> {
        self.plants.as_ref().map(|p| p.stats())
    }

    /// The plant pass's drawn list and the clock it was last drawn at ([`crate::plants::PlantPass::drawn`]).
    pub fn plant_drawn(&self) -> Option<(&crate::plants::PlantList, f64)> {
        self.plants.as_ref().map(|p| p.drawn())
    }

    /// The figures the next frame draws ([`Self::set_figures`]).
    pub fn figure_frame(&self) -> &crate::figures::FigureFrame {
        &self.figure_frame
    }

    /// The figures the next frame draws (H2's model pass). A change redraws.
    pub fn set_figures(&mut self, frame: crate::figures::FigureFrame) {
        if frame != self.figure_frame {
            self.figure_frame = frame;
            self.raster_current = false;
            self.version += 1;
            self.figures_version += 1;
        }
    }

    /// PIC-COST: the animals left out of the figures drawn ([`Self::set_figures`]) because the
    /// picture cannot show them, each one's id and place, in id order: the fine pass keeps
    /// their levels up from it, so one coming into view shows the level it would have. Not a
    /// change of what is drawn (no redraw).
    pub fn set_unposed_figures(&mut self, unposed: &[(u64, [f32; 3])]) {
        if self.unposed_figures == unposed {
            return;
        }
        self.unposed_version += 1;
        self.unposed_figures.clear();
        self.unposed_figures.extend_from_slice(unposed);
    }

    /// FINE-PREP: a count that moves with every change of the animals left out
    /// ([`Self::set_unposed_figures`]), and only then.
    pub fn unposed_version(&self) -> u64 {
        self.unposed_version
    }

    /// PIC-COST: where animal `id` is when the figures drawn leave it out
    /// ([`Self::set_unposed_figures`]).
    pub fn unposed_figure(&self, id: u64) -> Option<[f32; 3]> {
        self.unposed_figures.binary_search_by_key(&id, |u| u.0).ok().map(|i| self.unposed_figures[i].1)
    }

    /// FINE-BOOKS: every animal left out, by id ascending ([`Self::unposed_figure`]).
    pub(crate) fn unposed_figures(&self) -> &[(u64, [f32; 3])] {
        &self.unposed_figures
    }

    /// RESOLVE-DEFAULT: a count that moves with every change of the figures drawn (a body
    /// moved, posed, highlighted, come or gone), and only then: the temporal resolve's test
    /// of whether the animals moved on a paused world.
    pub fn figures_version(&self) -> u64 {
        self.figures_version
    }

    /// Write model cells for the figures at `first` ([`crate::figures::FigurePass::put_models`]).
    pub fn put_figure_models(
        &mut self,
        first: usize,
        cells: &[crate::figures::FigureVoxel],
    ) -> bool {
        self.figures.put_models(first, cells)
    }

    /// Tiles the atlas had no room for, over the run.
    pub fn figures_dropped(&self) -> u64 {
        self.figures_dropped
    }

    /// The latest model pass's atlas occupancy and any quality fallback.
    pub fn figure_atlas_stats(&self) -> crate::figures::FigureAtlasStats {
        self.figures.atlas_stats()
    }

    /// The latest fixed-walk step diagnostic sample when `CUBARIUM_WALK_DIAG=1`.
    pub fn walk_diag_sample(&self) -> Option<super::walk_diag::WalkDiagSample> {
        self.walk_diag.as_ref().and_then(|d| d.latest())
    }
}
impl VoxelRenderer {
    pub fn new(gpu: &Gpu, params: VoxelParams, textures: &VoxelTextures) -> Result<Self> {
        Self::with_pipelines(gpu, params, textures, Pipelines::All)
    }

    pub fn pipelines(&self) -> Pipelines {
        self.pipelines
    }

    #[cfg(test)]
    pub(crate) fn built_walk_variants(&self) -> [bool; 8] {
        std::array::from_fn(|i| self.walk[i].is_some())
    }

    /// Pipeline compilation is CPU work and may run on the caller's warm worker.
    /// Same-device descriptors are reused from the resident cache; each missing
    /// walk variant compiles independently, behind the driver's first-load guard.
    pub fn with_pipelines(
        gpu: &Gpu,
        params: VoxelParams,
        textures: &VoxelTextures,
        pipelines: Pipelines,
    ) -> Result<Self> {
        gpu.validated("voxel renderer construction", || {
            Self::build_with_pipelines(gpu, params, textures, pipelines, true, None)
        })
    }

    /// Like [`Self::with_pipelines`], offering the shared world layout to a
    /// background compiler once Bloom has taken the driver's first-load turn.
    /// With serial compilation the caller can use the layout after construction.
    pub fn with_pipeline_warmup(
        gpu: &Gpu,
        params: VoxelParams,
        textures: &VoxelTextures,
        pipelines: Pipelines,
        mut warm: impl FnMut(&wgpu::BindGroupLayout),
    ) -> Result<Self> {
        gpu.validated("voxel renderer construction", || {
            Self::build_with_pipelines(gpu, params, textures, pipelines, true, Some(&mut warm))
        })
    }

    /// World uploads and life data for a free-only host. The shared world ABI needs valid
    /// image bindings, so unused strip attachments start at one texel. A fixed-view record
    /// materializes them without changing the volumes, model buffers or staging state.
    pub fn with_deferred_strip(
        gpu: &Gpu,
        params: VoxelParams,
        textures: &VoxelTextures,
        pipelines: Pipelines,
    ) -> Result<Self> {
        gpu.validated("voxel upload renderer construction", || {
            Self::build_with_pipelines(gpu, params, textures, pipelines, false, None)
        })
    }

    fn build_with_pipelines(
        gpu: &Gpu,
        params: VoxelParams,
        textures: &VoxelTextures,
        pipelines: Pipelines,
        strip: bool,
        warm: Option<&mut dyn FnMut(&wgpu::BindGroupLayout)>,
    ) -> Result<Self> {
        gpu.check_alive()?;
        params.validate()?;
        ensure!(
            gpu.device.limits().max_sampled_textures_per_shader_stage
                >= super::WORLD_SAMPLED_TEXTURES,
            "voxel rendering requires 21 sampled textures per shader stage; adapter {} supports {}",
            gpu.name,
            gpu.device.limits().max_sampled_textures_per_shader_stage
        );
        ensure!(
            (textures.s, textures.rise) == (params.s, params.rise),
            "face texture projection differs"
        );
        ensure!(
            gpu.device.limits().max_immediate_size >= 64,
            "voxel rendering requires 64 immediate bytes"
        );
        let p = &params;
        let raster_size = (p.raster_w, p.raster_h);
        let volume = (p.width, p.height, p.depth);
        let target_size = if strip { (p.raster_w, p.raster_h, 1) } else { (1, 1, 1) };
        let raster_format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let walk_diag = super::shader::walk_diag_enabled().then(|| {
            super::walk_diag::WalkDiag::new(gpu, if strip { raster_size } else { (1, 1) })
        });
        let raster = plane(
            gpu,
            "voxel raster",
            target_size,
            wgpu::TextureDimension::D2,
            raster_format,
            true,
        );
        let backdrop = plane(
            gpu,
            "sky backdrop",
            if p.lit {
                target_size
            } else {
                (1, 1, 1)
            },
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba16Float,
            true,
        );
        let dummy_colour = plane(
            gpu,
            "unused float input",
            (1, 1, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba16Float,
            false,
        );
        let dummy_depth = plane(
            gpu,
            "unused depth input",
            (1, 1, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Depth32Float,
            false,
        );
        let mut world = vec![];
        let mut add = |name, size, dimension, format| {
            world.push(plane(gpu, name, size, dimension, format, false))
        };
        add(
            "voxel cells",
            volume,
            wgpu::TextureDimension::D3,
            wgpu::TextureFormat::Rgba8Uint,
        );
        add(
            "roof",
            volume,
            wgpu::TextureDimension::D3,
            wgpu::TextureFormat::R8Uint,
        );
        add(
            "styles",
            (4, MAX_STYLES as u32, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba32Float,
        );
        add(
            "glyphs",
            (p.s, (p.s + p.rise) * MAX_GLYPHS as u32, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::R8Uint,
        );
        let (tw, th) = textures.atlas_size();
        add(
            "face atlas",
            (tw, th, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let (vw, vh) = VoxelTextures::vine_size(p.s);
        add(
            "vine atlas",
            (vw, vh, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        add(
            "sky visibility",
            if p.lit { volume } else { (1, 1, 1) },
            wgpu::TextureDimension::D3,
            wgpu::TextureFormat::R8Uint,
        );
        let (cw, ch) = p.canopy_extent();
        add(
            "canopy",
            (cw, ch, 1),
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba16Uint,
        );
        add(
            "glow",
            p.glow_extent(),
            wgpu::TextureDimension::D3,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let mut upload = gpu.encoder("world atlases");
        gpu.upload_texture(
            &mut upload,
            &world[4].texture,
            wgpu::Origin3d::ZERO,
            extent((tw, th, 1)),
            4,
            &textures.rgba,
        )?;
        gpu.upload_texture(
            &mut upload,
            &world[5].texture,
            wgpu::Origin3d::ZERO,
            extent((vw, vh, 1)),
            4,
            &textures.vine_rgba,
        )?;
        gpu.queue.submit([upload.finish()]);
        let sunvis = SunVisVolume::new(gpu, p.effects.volume_on(p.lit), p.width, p.height, p.depth);
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: WORLD_STAGES,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<VoxelUniforms>() as u64),
            },
            count: None,
        }];
        for binding in 1..=19 {
            if binding == 14 {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: WORLD_STAGES,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                });
                continue;
            }
            let sample_type = match binding {
                1 | 2 | 4 | 7 | 8 | 19 => wgpu::TextureSampleType::Uint,
                13 | 16 => wgpu::TextureSampleType::Depth,
                9 | 10 => wgpu::TextureSampleType::Float { filterable: true },
                _ => wgpu::TextureSampleType::Float { filterable: false },
            };
            entries.push(wgpu::BindGroupLayoutEntry {
                binding,
                visibility: WORLD_STAGES,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: if matches!(binding, 1 | 2 | 7 | 9 | 10) {
                        wgpu::TextureViewDimension::D3
                    } else {
                        wgpu::TextureViewDimension::D2
                    },
                    multisampled: false,
                },
                count: None,
            });
        }
        for (binding, kind) in [
            (32, wgpu::SamplerBindingType::NonFiltering),
            (33, wgpu::SamplerBindingType::Filtering),
        ] {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding,
                visibility: WORLD_STAGES,
                ty: wgpu::BindingType::Sampler(kind),
                count: None,
            });
        }
        let world_layout = gpu.cached_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world ABI"),
            entries: &entries,
        });
        let nearest = gpu
            .device
            .create_sampler(&wgpu::SamplerDescriptor::default());
        let linear = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            // WRAP-RENDER: a torus's glow volume wraps in z as the ring's does in x.
            address_mode_w: if p.wrap_z { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge },
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut spec = Specialization([false; super::shader::SPEC_IDS]);
        for (i, &v) in p.effects.spec_constants(p.lit).iter().enumerate() {
            spec.0[i] = v != 0;
        }
        spec.0[10] = p.plants.is_some();
        spec.0[11] = true;
        let bloom = (strip && p.lit).then(|| Bloom::new(gpu, p)).transpose()?;
        if let Some(warm) = warm && bloom.is_some() && !crate::pipeline_cache::serial_compiles() {
            warm(&world_layout);
        }
        let mut figures = Figures::new(
            gpu,
            &world_layout,
            raster_size,
            volume,
            raster_format,
            p.lit.then_some(raster_format),
            p.lit,
            spec,
            strip,
        )?;
        // Stamped plants use the walk's depth directly; model plants replace
        // this input below. Establish it even when there is no model-plant pass.
        let walk_depth = figures.walk_depth.view.clone();
        figures.set_occluder(gpu, &walk_depth);
        let plants = match p.plants {
            Some(motion) => {
                let plants = Plants::new(
                    gpu,
                    &world_layout,
                    raster_size,
                    volume,
                    raster_format,
                    p.lit.then_some(raster_format),
                    p.lit,
                    spec,
                    motion,
                    &figures.walk_depth.view,
                    STAGING_RING,
                    strip,
                )?;
                figures.set_occluder(gpu, &plants.occluder.view);
                Some(plants)
            }
            None => None,
        };
        let walk_skip = super::walk_skip::WalkSkip::new(gpu, &world[0].view, volume);
        // The walk's passes (its variants, the sky, the weather: one module) read the skip
        // map in group 1; every other pass keeps the world group alone.
        let layout = gpu.cached_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world passes"),
            bind_group_layouts: &[Some(&world_layout), Some(walk_skip.layout())],
            immediate_size: 0,
        });
        let mut targets = if p.lit {
            vec![
                Some(raster_format),
                Some(raster_format),
                Some(wgpu::TextureFormat::R32Float),
            ]
        } else {
            vec![
                Some(raster_format),
                None,
                Some(wgpu::TextureFormat::R32Float),
            ]
        };
        if walk_diag.is_some() {
            targets.push(Some(wgpu::TextureFormat::Rg32Uint));
        }
        let (walk, sky_pipeline, weather_pipeline) = std::thread::scope(|scope| -> Result<_> {
            let all = pipelines == Pipelines::All;
            let jobs: Vec<_> = (0..8)
                .map(|index| {
                    let weather = index & 2 != 0;
                    let pose = index & 1 != 0;
                    let plant_light = index & 4 != 0;
                    let wanted = (!weather || p.lit) && (all || (!pose && !plant_light));
                    let mut flags = spec;
                    flags.0[8] = weather;
                    flags.0[9] = pose;
                    flags.0[11] = plant_light;
                    let layout = &layout;
                    let targets = &targets;
                    wanted.then(|| {
                        scope.spawn(move || {
                            fullscreen(gpu, layout, Shader::Voxel, flags, targets, false)
                        })
                    })
                })
                .collect();
            let sky = p.lit.then(|| {
                scope.spawn(|| {
                    let mut flags = spec;
                    flags.0[6] = true;
                    fullscreen(
                        gpu,
                        &layout,
                        Shader::Voxel,
                        flags,
                        &[Some(wgpu::TextureFormat::Rgba16Float)],
                        false,
                    )
                })
            });
            let weather = p.lit.then(|| {
                scope.spawn(|| {
                    let mut flags = spec;
                    flags.0[7] = true;
                    fullscreen(
                        gpu,
                        &layout,
                        Shader::Weather,
                        flags,
                        &[Some(raster_format)],
                        true,
                    )
                })
            });
            let mut walk = Vec::with_capacity(8);
            for job in jobs {
                walk.push(match job {
                    Some(job) => Some(
                        job.join()
                            .map_err(|_| anyhow::anyhow!("walk pipeline builder panicked"))??,
                    ),
                    None => None,
                });
            }
            let sky = match sky {
                Some(job) => Some(
                    job.join()
                        .map_err(|_| anyhow::anyhow!("sky pipeline builder panicked"))??,
                ),
                None => None,
            };
            let weather = match weather {
                Some(job) => Some(
                    job.join()
                        .map_err(|_| anyhow::anyhow!("weather pipeline builder panicked"))??,
                ),
                None => None,
            };
            Ok((walk, sky, weather))
        })?;
        let staging = Staging {
            voxels: Vec::new(),
            held: Vec::new(),
            roof: vec![0; p.voxel_count()],
            styles: vec![VoxelStyle::default(); MAX_STYLES],
            glyphs: vec![0; p.glyph_bytes()],
            sky: vec![0; p.sky_bytes()],
            canopy: vec![0; p.canopy_bytes()],
            glow: vec![0; p.glow_bytes()],
        };
        let uniform_stride =
            (std::mem::size_of::<VoxelUniforms>() as u64).div_ceil(u64::from(
                gpu.device.limits().min_uniform_buffer_offset_alignment,
            )) * u64::from(gpu.device.limits().min_uniform_buffer_offset_alignment);
        let uniforms = upload::buffer(
            gpu,
            "world uniform ring",
            uniform_stride * STAGING_RING as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let emit_buffers = (0..STAGING_RING)
            .map(|_| {
                upload::buffer(
                    gpu,
                    "world emitter table",
                    (EMIT_TABLE * 16) as u64,
                    wgpu::BufferUsages::STORAGE,
                )
            })
            .collect();
        let upload_capacity = ring_slot_bytes(&p, &world, uniform_stride, FeedPlanes::default());
        let uploads = UploadRing::new(gpu, upload_capacity, STAGING_RING);
        let mut renderer = Self {
            device_id: gpu.id(),
            uploads,
            uniforms,
            uniform_stride,
            emit_buffers,
            emit_version: 0,
            emit_written: vec![u64::MAX; STAGING_RING],
            world_groups: vec![],

            closed: false,
            timing: Default::default(),
            params,
            raster,
            strip_ready: strip,
            walk_diag,
            walk_skip,
            walk_skip_on: super::walk_skip::env_override().unwrap_or(true),
            backdrop,
            dummy_colour,
            dummy_depth,
            world,
            tex_mask: textures.mask(),
            solid_plant_glyphs: 0,
            vine_on: textures.vine_on,
            sunvis,
            bloom,
            figures,
            plants,
            plant_recorded: vec![false; STAGING_RING],
            world_layout,
            pipelines,
            sky_lift: 0.0,
            walk,
            sky_pipeline,
            weather_pipeline,
            nearest,
            linear,
            present: HashMap::new(),
            present_frames: Default::default(),
            staging,
            staging_whole: None,
            sliced_whole: false,
            hold: false,
            front_complete: false,
            front_first: None,
            slice_bytes: SLICE_BYTES,
            back: None,
            back_z: 0,
            released: None,
            store_of: None,
            held_of: None,
            ring: StagingRing::new(STAGING_RING),
            // One store holds the slow planes for both buffers ([`Staging`]).
            slow: SlowPlanes::new(1),
            owed: BrickOwed::new(p.width, p.height, p.depth),
            carried: vec![Carried::default(); STAGING_RING],
            last_upload: 0,
            last_upload_ms: 0.0,
            upload_totals: (0, 0),
            frame_uploads: vec![(0, 0); STAGING_RING],
            dirty: false,
            raster_current: false,
            upload_only: false,
            staged: false,
            pose_tables: vec![PoseTable::EMPTY; STAGING_RING],
            drawn_poses: PoseTable::EMPTY,
            posing: false,
            emit_curve_tables: vec![[0; MAX_STYLES]; STAGING_RING],
            drawn_emit_curves: [0; MAX_STYLES],
            curving: false,
            curve_gain: vec![],
            emit_cells: vec![],
            particles: Default::default(),
            pods: Default::default(),
            emit_scratch: vec![],
            clock: FrameClock::default(),
            weather: crate::weather::Weather::CLEAR_NOON,
            capture_day: None,
            capture_year: None,
            capture_clouds: None,
            capture_light: None,
            exposure: None,
            weather_ease: Default::default(),
            weather_at: 0.0,
            look: crate::weather::noon(p),
            fog_floor: p.height as f32 * 0.25,
            water_visible: false,
            version: 0,
            redrew: true,
            view_x: 0,
            view_y: 0,
            projection_base: p.base,
            projection_height: p.raster_h,
            highlight: None,
            last_done: None,
            world_suns: [([0.; 3], None); STAGING_RING],
            figure_frame: Default::default(),
            unposed_figures: Vec::new(),
            unposed_version: 0,
            figures_version: 0,
            figures_dropped: 0,
            feed: FeedPlanes::default(),
            feed_emit: None,
            resolved_light: None,
            plant_light: plane(gpu, "empty plant light", (1,1,1), wgpu::TextureDimension::D2, wgpu::TextureFormat::R32Uint, false),
            feed_emit_view: 0,
        };
        renderer.world_groups = (0..STAGING_RING)
            .map(|slot| renderer.make_world_groups(gpu, slot))
            .collect();
        gpu.check_alive()?;
        Ok(renderer)
    }
    /// A tool may still request the fixed view after a free-only construction.
    pub fn ensure_strip_targets(&mut self, gpu: &Gpu) -> Result<()> {
        if self.strip_ready {
            return Ok(());
        }
        let p = &self.params;
        let size = (p.raster_w, p.raster_h, 1);
        // Build the fallible bloom before replacing any shared bindings.
        let bloom = p.lit.then(|| Bloom::new(gpu, p)).transpose()?;
        self.raster = plane(
            gpu, "voxel raster", size, wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8UnormSrgb, true,
        );
        self.backdrop = plane(
            gpu, "sky backdrop", if p.lit { size } else { (1, 1, 1) },
            wgpu::TextureDimension::D2, wgpu::TextureFormat::Rgba16Float, true,
        );
        self.walk_diag = super::shader::walk_diag_enabled()
            .then(|| super::walk_diag::WalkDiag::new(gpu, (p.raster_w, p.raster_h)));
        self.bloom = bloom;
        self.figures.build_strip_targets(gpu);
        let walk_depth = self.figures.walk_depth.view.clone();
        self.figures.set_occluder(gpu, &walk_depth);
        if let Some(plants) = &mut self.plants {
            plants.build_strip_targets(gpu, &walk_depth);
            self.figures.set_occluder(gpu, &plants.occluder.view);
        }
        self.world_groups = (0..STAGING_RING)
            .map(|slot| self.make_world_groups(gpu, slot)).collect();
        self.strip_ready = true;
        self.raster_current = false;
        Ok(())
    }

    fn make_world_groups(&self, gpu: &Gpu, slot: usize) -> [wgpu::BindGroup; 6] {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.uniforms,
                offset: self.uniform_stride * slot as u64,
                size: wgpu::BufferSize::new(std::mem::size_of::<VoxelUniforms>() as u64),
            }),
        }];
        for (i, plane) in self.world.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: i as u32 + 1,
                resource: wgpu::BindingResource::TextureView(if i == 0 { self.light_volume_view() } else { &plane.view }),
            });
        }
        let plant_z = self
            .plants
            .as_ref()
            .map_or(&self.figures.walk_depth.view, |p| &p.occluder.view);
        let plant_surface = self
            .plants
            .as_ref()
            .and_then(|p| p.weather_surface.as_ref())
            .map_or(&self.backdrop.view, |p| &p.view);
        let figure_surface = self
            .figures
            .weather_surface
            .as_ref()
            .map_or(&self.backdrop.view, |p| &p.view);
        for (binding, view) in [
            (10, &self.sunvis.view),
            (11, &self.backdrop.view),
            (
                12,
                self.bloom
                    .as_ref()
                    .map_or(&self.backdrop.view, |b| &b.emission),
            ),
            (13, &self.figures.sun.view),
            (15, plant_z),
            (16, &self.figures.comp_depth.view),
            (17, plant_surface),
            (18, figure_surface),
            (19, &self.plant_light.view),
        ] {
            entries.push(wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            });
        }
        entries.extend([
            wgpu::BindGroupEntry {
                binding: 14,
                resource: self.feed_emit.as_ref().unwrap_or(&self.emit_buffers[slot]).as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 32,
                resource: wgpu::BindingResource::Sampler(&self.nearest),
            },
            wgpu::BindGroupEntry {
                binding: 33,
                resource: wgpu::BindingResource::Sampler(&self.linear),
            },
        ]);
        let world_group = |excluded: &[u32]| {
            let entries: Vec<_> = entries
                .iter()
                .map(|entry| wgpu::BindGroupEntry {
                    binding: entry.binding,
                    resource: if excluded.contains(&entry.binding) {
                        wgpu::BindingResource::TextureView(if matches!(entry.binding, 13 | 16) {
                            &self.dummy_depth.view
                        } else {
                            &self.dummy_colour.view
                        })
                    } else {
                        entry.resource.clone()
                    },
                })
                .collect();
            gpu.bind_group(&wgpu::BindGroupDescriptor {
                label: Some("pass world inputs"),
                layout: &self.world_layout,
                entries: &entries,
            })
        };
        [
            world_group(&[]),
            world_group(&[11, 17, 18]),
            world_group(&[13]),
            world_group(&[12, 15]),
            world_group(&[12, 15, 17]),
            world_group(&[12, 16, 18]),
        ]
    }

    #[cfg(test)]
    pub(super) fn plant_tips(&self) -> &[f32] {
        self.plants.as_ref().unwrap().drawn_tips()
    }
    /// The world inputs of the newest finished frame (its uniform block and every world
    /// texture) and their layout, for a pass of its own: the render core
    /// (`super::render_core`) draws the same world from a free camera.
    pub fn world_inputs(&self) -> Option<(&wgpu::BindGroupLayout, &wgpu::BindGroup)> {
        let slot = self.last_done?;
        Some((&self.world_layout, &self.world_groups[slot][0]))
    }
    /// Direction in the uniform bound by world_inputs, including between frame retirements.
    pub(crate) fn world_sun(&self) -> [f32; 3] {
        self.last_done.map_or([0.;3], |slot| self.world_suns[slot].0)
    }
    /// Solar phase of the same world uniform the core uses to project shadows.
    pub fn world_solar_phase(&self) -> Option<f32> {
        self.last_done.and_then(|slot| self.world_suns[slot].1)
    }
    /// Has a frozen-day capture reached the sun uniform that the render core will read?
    pub fn capture_sun_is_bound(&self) -> bool {
        let want = self.sun_direction();
        let n = want.iter().map(|x| x*x).sum::<f32>().sqrt().max(0.000001);
        let got = self.world_sun();
        let m = got.iter().map(|x| x*x).sum::<f32>().sqrt().max(0.000001);
        (0..3).all(|i| (want[i]/n - got[i]/m).abs() < 0.000005)
    }
    /// What the pack waiting for a frame carries (the whole volume, or these 8³ bricks):
    /// what the next frame uploads, and what the free camera's render core rebuilds its
    /// bricks under (APP-FRAME). `None` while no pack waits.
    pub fn waiting_carried(&self) -> Option<&crate::voxel::Carried> {
        if !self.ring.for_pack_waiting() {
            return None;
        }
        self.ring.for_pack().map(|i| &self.carried[i])
    }
    /// The world inputs' layout, from construction on (no frame needed): what the render
    /// core's pipelines are compiled against ahead of its first frame.
    pub fn world_layout(&self) -> &wgpu::BindGroupLayout {
        &self.world_layout
    }
    /// The device this renderer was made on ([`Gpu::id`]): its resources, layouts among
    /// them, belong to that device alone.
    pub fn device_id(&self) -> u64 {
        self.device_id
    }
    /// The voxel cells (`rgba8uint`, one texel a voxel, x round the ring), which the render
    /// core's brick hierarchy is built from.
    pub fn volume_view(&self) -> &wgpu::TextureView {
        &self.world[0].view
    }
    pub(crate) fn light_volume_view(&self) -> &wgpu::TextureView {
        self.resolved_light.as_ref().unwrap_or_else(|| self.volume_view())
    }
    /// **RENDER-FEED: hand the volume, and the roof and sky planes where `roof` and `sky`, to
    /// the GPU world** (`super::world_feed`): they are made again with the usages its kernels
    /// write them by (`VOLUME_USAGE`, `ROOF_USAGE`, `SKY_USAGE`; the sky plane only on the lit
    /// tier), every bind group over them with them, and from now on no frame uploads them.
    /// The walk's skip map, which follows uploads, is turned off. Call it before any frame and
    /// before a render core is made over this renderer.
    pub fn take_feed_planes(&mut self, gpu: &Gpu, roof: bool, sky: bool) -> Result<()> {
        use super::world_feed::{ROOF_USAGE, SKY_USAGE, VOLUME_USAGE};
        ensure!(!self.feed.volume, "the feed planes are taken once");
        let p = &self.params;
        let volume = (p.width, p.height, p.depth);
        let copies = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
        let make = |name: &str, format, usage| {
            let texture = gpu.texture(name, extent(volume), wgpu::TextureDimension::D3, format, usage | copies);
            let view = texture.create_view(&Default::default());
            Plane { texture, view }
        };
        self.world[0] = make("voxel cells", wgpu::TextureFormat::Rgba8Uint, VOLUME_USAGE);
        if roof {
            self.world[1] = make("roof", wgpu::TextureFormat::R8Uint, ROOF_USAGE);
        }
        let sky = sky && p.lit;
        if sky {
            self.world[6] = make("sky visibility", wgpu::TextureFormat::R8Uint, SKY_USAGE);
        }
        self.walk_skip = super::walk_skip::WalkSkip::new(gpu, &self.world[0].view, volume);
        self.walk_skip_on = false;
        self.world_groups = (0..STAGING_RING).map(|slot| self.make_world_groups(gpu, slot)).collect();
        self.feed = FeedPlanes { volume: true, roof, sky, life: false };
        gpu.check_alive()
    }
    /// **RF-SWITCH 3: the plants are the GPU instances'** (`life_feed::LifeFeed`): the plant
    /// pass draws the expansion (`PlantMotion::feed_life`, so a render core made from now on
    /// is built with `FEED_LIFE`), and the canopy and glow planes and the emitter table are
    /// the feed's ([`Self::canopy_texture`], [`Self::glow_texture`], [`Self::feed_emit`]):
    /// no frame uploads them from a pack. After [`Self::take_feed_planes`], before any core.
    pub fn take_feed_life(&mut self, gpu: &Gpu) -> Result<()> {
        ensure!(self.feed.volume, "the volume is the feed's first");
        ensure!(self.frames_in_flight() == 0, "take the feed before recording frames");
        self.params = self.params.with_feed_life();
        self.feed.life = true;
        // No frame owns a slot yet. Size the ring for just the data left
        // in the pack after the world and its plants moved onto the GPU.
        let capacity = ring_slot_bytes(&self.params, &self.world, self.uniform_stride, self.feed);
        self.uploads = UploadRing::new(gpu, capacity, STAGING_RING);
        self.feed_emit = Some(upload::buffer(gpu, "feed emitter table", (EMIT_TABLE * 16) as u64, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST));
        self.feed_emit_view = 0;
        self.world_groups = (0..STAGING_RING).map(|slot| self.make_world_groups(gpu, slot)).collect();
        gpu.check_alive()
    }
    /// The canopy plane (`RGBA16Uint`, [`VoxelParams::canopy_extent`]).
    pub fn canopy_texture(&self) -> &wgpu::Texture {
        &self.world[7].texture
    }
    /// The glow volume (`RGBA8Unorm`, [`VoxelParams::glow_extent`]).
    pub fn glow_texture(&self) -> &wgpu::Texture {
        &self.world[8].texture
    }
    /// The candle curves' gains this frame (index 0 steady, as `life_feed` takes them).
    pub fn emit_gains(&self) -> Vec<f32> {
        let mut g: Vec<f32> = self.curve_gain.clone();
        if g.is_empty() {
            g.push(1.0);
        }
        g[0] = 1.0;
        g
    }
    /// The breeze the plant pass sways in, its clock and the rain (`None`: no plant pass).
    pub fn life_wind(&self) -> Option<super::life_feed::LifeWind> {
        self.plants.as_ref().map(|p| p.wind())
    }
    /// Bind the published sparse light pages, including after an atlas grows
    /// or a renderer is replaced. Previous draws retain their own view.
    pub fn set_plant_light(&mut self, gpu: &Gpu, atlas: &wgpu::Texture, resolved: &wgpu::TextureView) {
        if self.plant_light.texture != *atlas || self.resolved_light.as_ref() != Some(resolved) {
            self.resolved_light = Some(resolved.clone());
            self.plant_light = Plane { texture: atlas.clone(), view: atlas.create_view(&Default::default()) };
            self.world_groups = (0..STAGING_RING).map(|slot| self.make_world_groups(gpu, slot)).collect();
        }
    }

    /// **RF-SWITCH 3: this frame's emitter table** (`life_feed::LifeFeed::record_emit_table`'s
    /// `cap` entries in `table`, its `view.w`), into `encoder` ahead of the frame that draws
    /// with it: copied into the table every frame slot binds, and the view into the frame
    /// last recorded (the free camera's core draws with it) and every frame recorded after.
    pub fn feed_emit(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, up: &mut super::upload::Upload<'_>, table: &wgpu::Buffer, cap: u32, view: u32) -> Result<()> {
        let bytes = u64::from(cap) * 16;
        if self.feed_emit.as_ref().is_some_and(|b| b.size() < bytes) {
            self.feed_emit = Some(upload::buffer(gpu, "feed emitter table", bytes.next_power_of_two(), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST));
            self.world_groups = (0..STAGING_RING).map(|slot| self.make_world_groups(gpu, slot)).collect();
        }
        let Some(dst) = &self.feed_emit else { return Ok(()) };
        if bytes > 0 {
            encoder.copy_buffer_to_buffer(table, 0, dst, 0, bytes);
        }
        self.feed_emit_view = view;
        if let Some(slot) = self.last_done {
            let at = self.uniform_stride * slot as u64 + std::mem::offset_of!(crate::voxel::VoxelUniforms, view) as u64 + 12;
            up.bytes(encoder, &self.uniforms, at, bytemuck::bytes_of(&view))?;
        }
        Ok(())
    }
    /// The planes the GPU world owns ([`Self::take_feed_planes`]).
    pub fn feed_planes(&self) -> FeedPlanes {
        self.feed
    }
    /// The volume texture (the GPU world composes it).
    pub fn volume_texture(&self) -> &wgpu::Texture {
        &self.world[0].texture
    }
    /// The roof texture (`R8Uint`, the world's dims).
    pub fn roof_texture(&self) -> &wgpu::Texture {
        &self.world[1].texture
    }
    /// The sky plane (`R8Uint`, the world's dims on the lit tier; one texel otherwise).
    pub fn sky_texture(&self) -> &wgpu::Texture {
        &self.world[6].texture
    }
    /// RC-LIFE: what the render core's animal and plant passes draw from: the figures this
    /// frame draws, the figure pass (its model cells), and the plant pass, if any.
    pub(crate) fn life_inputs(
        &self,
    ) -> (
        &crate::figures::FigureFrame,
        &Figures,
        Option<&super::geometry::Plants>,
    ) {
        (&self.figure_frame, &self.figures, self.plants.as_ref())
    }
    /// How many buffers each frame's upload slot is split into (1 unless the ring
    /// is over the device's `max_buffer_size`, as a 512x128x512 world's is).
    pub fn upload_segments(&self) -> usize {
        self.uploads.segments()
    }
    /// UPLOAD-RING: one ring slot's mapped bytes.
    pub fn upload_slot_bytes(&self) -> u64 {
        self.uploads.slot_bytes()
    }
    /// UPLOAD-RING: the one-shot buffers frames have taken past their ring slots.
    pub fn upload_spills(&self) -> super::upload::Spilled {
        self.uploads.spilled()
    }
    pub fn params(&self) -> VoxelParams {
        self.params
    }
    /// SKY-PLANES: slow plane `plane` (the roof or the sky) at key `to` is its content at key
    /// `from` but in `boxes` ([`SlowPlanes::note`]): packs and uploads from a buffer or images
    /// holding `from` move only the boxes.
    pub fn note_plane_change(&mut self, plane: usize, from: u64, to: u64, boxes: Vec<crate::voxel::PlaneBox>) {
        self.slow.note(plane, from, to, boxes);
    }
    /// RB-UNTANGLE: the slow planes' keys the staging store holds (`u64::MAX`: none yet).
    pub fn store_keys(&self) -> [u64; SLOW_PLANES] {
        self.slow.held_keys(STORE)
    }

    /// RB-UNTANGLE: which slow planes a [`Self::stage`] under `keys` must write into the
    /// staging store (it holds another key), among the planes this renderer has (a plane
    /// of no bytes, such as the flat tier's sky, never needs writing).
    pub fn store_lacks(&self, keys: [u64; SLOW_PLANES]) -> [bool; SLOW_PLANES] {
        let write = self.slow.would_write(STORE, keys);
        let b = &self.staging;
        let sizes = [b.roof.len(), b.glyphs.len(), b.sky.len(), b.glow.len(), b.styles.len(), b.canopy.len()];
        let mut out = [false; SLOW_PLANES];
        for i in 0..SLOW_PLANES {
            out[i] = write[i] && sizes[i] > 0;
        }
        out
    }

    /// Whether plants are drawn as models (the pack writes their list).
    pub fn has_plant_pass(&self) -> bool {
        self.plants.is_some()
    }

    /// RB-UNTANGLE-2: **what the staging store holds**, for a renderer that replaces this one
    /// (a detail zoom): the slow planes' keys and bytes, and the newest pack's style table,
    /// pose table, emit curves and plant list. `None` before anything was staged.
    pub fn stored(&self) -> Option<Stored<'_>> {
        let at = self.store_of?;
        let b = &self.staging;
        Some(Stored {
            keys: self.slow.held_keys(STORE),
            roof: &b.roof,
            glyphs: &b.glyphs,
            sky: &b.sky,
            canopy: &b.canopy,
            glow: &b.glow,
            styles: &b.styles,
            poses: &self.pose_tables[at],
            emit_curves: &self.emit_curve_tables[at],
            plants: self.plants.as_ref().map(|p| p.staged(at)),
        })
    }

    pub fn stage(&mut self, keys: [u64; SLOW_PLANES], fill: impl FnOnce(VoxelStaging<'_>)) -> bool {
        let Some(into) = self.ring.for_pack() else {
            return false;
        };
        // UPLOAD-RING-2: the store holds a pack a recorded frame carries, and that frame may
        // still be dropped: hold its bytes (a swap, no copy) until it retires.
        if let Some(j) = self.store_of
            && j != into
            && self.ring.read_by_frame(j)
        {
            debug_assert!(self.held_of.is_none(), "one held pack: both buffers are never read and packed at once");
            std::mem::swap(&mut self.staging.voxels, &mut self.staging.held);
            self.held_of = Some(j);
        }
        self.store_of = Some(into);
        // RB-UNTANGLE-3: a new pack: a whole volume going up in slices starts again.
        self.back_z = 0;
        let (write, regions) = self.slow.pack_regions(STORE, keys);
        let b = &mut self.staging;
        self.pose_tables[into] = PoseTable::EMPTY;
        self.emit_curve_tables[into].fill(0);
        self.carried[into] = Carried::default();
        let mut styles_key = 0;
        fill(VoxelStaging {
            plants: self.plants.as_mut().map(|p| p.staging(into)),
            voxels: &mut b.voxels,
            roof: &mut b.roof,
            styles: &mut b.styles,
            glyphs: &mut b.glyphs,
            sky: &mut b.sky,
            canopy: &mut b.canopy,
            glow: &mut b.glow,
            poses: &mut self.pose_tables[into],
            emit_curves: &mut self.emit_curve_tables[into],
            write,
            regions,
            owed: &mut self.owed,
            carried: &mut self.carried[into],
            styles_key: &mut styles_key,
        });
        self.slow.restamp(STORE, PLANE_STYLES, styles_key);
        let (copy, boxes) = self.slow.would_upload_regions(STORE);
        let v = &mut self.staging.voxels;
        if self.carried[into].full {
            self.staging_whole = Some(into);
        } else {
            self.staging_whole = None;
            // A whole volume's room, once a pack carries bricks again.
            if v.capacity() > 4 * v.len().max(STAGING_KEEP) {
                v.shrink_to(2 * v.len().max(STAGING_KEEP));
            }
        }
        if self.carried[into].full {
            // A whole newer pack leaves a dropped frame nothing to add.
            self.release_held();
        }
        self.last_upload = image_upload_bytes(&self.params, &self.carried[into], copy, &boxes);
        self.ring.packed(into);
        self.dirty = true;
        self.staged = true;
        self.raster_current = false;
        self.version += 1;
        true
    }
}
/// RB-UNTANGLE-3: planes `z0..z1` of the waiting whole volume `src` into the back image
/// (made the first time, like `volume`), through this frame's upload slot.
#[allow(clippy::too_many_arguments)]
fn write_slice(
    gpu: &Gpu,
    back: &mut Option<Plane>,
    volume: &wgpu::Texture,
    src: &[VoxelTexel],
    (w, h, d): (u32, u32, u32),
    writer: &mut super::upload::Upload<'_>,
    encoder: &mut wgpu::CommandEncoder,
    z0: u32,
    z1: u32,
) -> Result<()> {
    let back = back.get_or_insert_with(|| plane(gpu, "voxels (back)", (w, h, d), volume.dimension(), volume.format(), false));
    let plane_texels = w as usize * h as usize;
    ensure!(src.len() >= d as usize * plane_texels, "the staging store does not hold the whole volume its pack carries");
    writer.texture(
        encoder,
        &back.texture,
        wgpu::Origin3d { x: 0, y: 0, z: z0 },
        extent((w, h, z1 - z0)),
        4,
        bytemuck::cast_slice(&src[z0 as usize * plane_texels..z1 as usize * plane_texels]),
    )
}

impl VoxelRenderer {
    /// UPLOAD-RING-2: the held pack's bytes go; a brick store's room stays for the next swap,
    /// a whole volume's goes back.
    fn release_held(&mut self) {
        self.held_of = None;
        let h = &mut self.staging.held;
        h.clear();
        if h.capacity() > 2 * STAGING_KEEP {
            *h = Vec::new();
        }
    }
}
/// The [`SlowPlanes`] buffer the one staging store is ([`Staging`]).
const STORE: usize = 0;
/// RB-UNTANGLE-3: the bytes of a whole volume one frame carries while it goes up in slices
/// ([`VoxelRenderer::slice_planes`]): 32 MiB, an eighth of a 512 × 256 × 512 world (eight
/// frames), the whole of a world up to 32 MiB (one frame, as before).
pub const SLICE_BYTES: u64 = 32 << 20;
/// Texels of brick room the staging store keeps however few bricks a pack carries: 4 MiB.
const STAGING_KEEP: usize = 1 << 20;
/// UPLOAD-RING: a ring slot holds this share of the volume's bricks (packed tight,
/// [`super::upload::Upload::bricks`]) and of each one-byte volume plane's texels (the roof's
/// and the sky's changed boxes). More than that in one frame — past a quarter of the bricks a
/// pack carries the whole volume anyway — goes through one-shot buffers.
const RING_SHARE: u64 = 16;

/// One ring slot's bytes (UPLOAD-RING): what a frame usually uploads,
/// excluding the planes and plants the GPU feed owns.
/// - a sixteenth of the volume's bricks, and of the roof's and the sky's texels;
/// - the small planes whole: styles, glyphs, canopy and glow;
/// - the figures' and plants' geometry, the emitter table and the uniform block.
///
/// Not the whole volume, the whole roof or sky, nor the sun visibility volume: a frame that
/// carries one of those (the first frame, a load, a resize, a terrain change the notes cannot
/// box, a sun bake) takes one-shot buffers past its slot ([`super::upload::UploadRing`]).
fn ring_slot_bytes(p: &VoxelParams, world: &[Plane], uniform_stride: u64, feed: FeedPlanes) -> u64 {
    let (bw, bh, bd) = brick_dims(p.width, p.height, p.depth);
    let bricks = u64::from(bw * bh * bd).div_ceil(RING_SHARE);
    let plane = |i: usize| {
        let t = &world[i].texture;
        upload::texture_bytes(t.size(), t.format().block_copy_size(None).unwrap())
    };
    let volume = if feed.volume { 0 } else { upload::bricks_bytes(bricks, BRICK, 4) };
    let roof = if feed.roof { 0 } else { plane(1) };
    let sky = if p.lit && !feed.sky { plane(6) } else { 0 };
    let life = if feed.life { 0 } else { plane(7) + plane(8) + (EMIT_TABLE * 16) as u64 };
    volume + (roof + sky).div_ceil(RING_SHARE)
        + plane(2) + plane(3) + life
        + super::geometry::upload_capacity(!feed.life)
        + uniform_stride
        + super::walk_skip::WalkSkip::list_bytes((p.width, p.height, p.depth))
        + 4096
}
fn solid_plant_glyphs(atlas: &[u8], s: u32, rise: u32) -> u32 {
    let tile_size = s as usize * (s + rise) as usize;
    let mut mask = 0;
    for tile in 8 * usize::from(PART_TRUNK)..8 * (usize::from(PART_CROWN_HEART) + 1) {
        let texels = &atlas[tile * tile_size..(tile + 1) * tile_size];
        if texels.iter().all(|q| q >> 2 != 63) { mask |= 1 << tile; }
    }
    mask
}

#[test]
fn solid_plant_glyphs_require_every_front_and_cap_texel() {
    let (s, rise) = (4, 2);
    let stride = 24;
    let mut atlas = vec![0; MAX_GLYPHS * stride];
    for (tile, offset) in [(8, 0), (9, 15), (18, 16), (31, 23)] {
        atlas[tile * stride + offset] = 0xff;
    }
    let mask = solid_plant_glyphs(&atlas, s, rise);
    for tile in 8..32 {
        assert_eq!(mask & (1 << tile) != 0, ![8, 9, 18, 31].contains(&tile));
    }
}

fn extent(size: (u32, u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: size.2,
    }
}
fn plane(
    gpu: &Gpu,
    name: &str,
    size: (u32, u32, u32),
    dimension: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
    render: bool,
) -> Plane {
    let texture = gpu.texture(
        name,
        extent(size),
        dimension,
        format,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | if render {
                wgpu::TextureUsages::RENDER_ATTACHMENT
            } else {
                wgpu::TextureUsages::empty()
            },
    );
    let view = texture.create_view(&Default::default());
    Plane { texture, view }
}
fn fullscreen(
    gpu: &Gpu,
    layout: &wgpu::PipelineLayout,
    shader: Shader,
    spec: Specialization,
    formats: &[Option<wgpu::TextureFormat>],
    blend: bool,
) -> Result<wgpu::RenderPipeline> {
    let vertex = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("fullscreen"),
        source: wgpu::ShaderSource::Wgsl(Shader::Fullscreen.runtime_source().into()),
    });
    // WGPU-WALK-GAP diagnostic: an offline-optimised module in place of the WGSL, when one
    // is supplied (`shader::spirv_override`); it has no overrides left to set.
    // SHADER-INLINE: an inlined module is specialised already and sets no constants either.
    let spirv = super::shader::spirv_override(shader, spec);
    let (fragment, set_constants) = match spirv {
        Some(words) => (
            gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(shader.name()),
                source: wgpu::ShaderSource::SpirV(words.into()),
            }),
            false,
        ),
        None => gpu.fragment_module(shader, spec),
    };
    let owned_constants = if set_constants { shader.runtime_constants(spec)? } else { Vec::new() };
    let constants: Vec<_> = owned_constants
        .iter()
        .map(|(k, v)| (k.as_str(), *v))
        .collect();
    let targets: Vec<_> = formats
        .iter()
        .map(|&format| {
            format.map(|format| wgpu::ColorTargetState {
                format,
                blend: blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })
        })
        .collect();
    gpu.cached_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(shader.name()),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &vertex,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            targets: &targets,
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl VoxelRenderer {
    pub fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: Option<TargetSlot<'_>>,
    ) -> Result<()> {
        let before = self.ring.in_flight();
        let result = self.record_inner(gpu, encoder, target);
        if result.is_err() && self.ring.in_flight() > before {
            self.discard_frame();
        }
        result
    }
    fn record_inner(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: Option<TargetSlot<'_>>,
    ) -> Result<()> {
        gpu.check_alive()?;
        ensure!(!self.closed, "voxel renderer is destroyed");
        ensure!(
            self.ring.in_flight() < STAGING_RING,
            "renderer is at frame capacity"
        );
        ensure!(self.staged, "VoxelRenderer::record before first stage");
        if !self.upload_only {
            self.ensure_strip_targets(gpu)?;
        }
        let timing = self.timing.begin(gpu, 12);
        if let Some(t) = &timing {
            t.stamp(encoder, 0);
        }
        let (w, h, dd) = (self.params.width, self.params.height, self.params.depth);
        // Whatever was packed is this frame's to upload, and its buffer is this frame's
        // until it retires. A frame that uploads nothing still takes a place in the
        // ring's order, so retirements and frames stay one to one.
        // RB-UNTANGLE-3: a whole volume going up in slices: this frame carries the next slice
        // into the back image and leaves the pack waiting, unless the slice is its last.
        let slice = self.slicing().then(|| {
            let z0 = self.back_z.min(dd);
            let z1 = (z0 + self.slice_planes()).min(dd);
            (z0, z1, z1 >= dd)
        });
        // RB-UNTANGLE-4: a held pack stays waiting; only a slice short of the last goes up.
        let held = self.hold && self.ring.waiting().is_some();
        let slice = if held { slice.filter(|s| !s.2) } else { slice };
        let frame = match slice {
            Some((_, _, false)) => self.ring.record_keeping_pack(),
            _ if held => self.ring.record_keeping_pack(),
            _ => self.ring.record(),
        };
        self.plant_recorded[frame.slot] = false;
        self.frame_uploads[frame.slot] = (0, 0);
        self.present_frames.push_back(None);
        let upload_started = std::time::Instant::now();
        let mut writer = self.uploads.begin(gpu, frame.slot)?;
        let upload = self.dirty && frame.staging.is_some();
        self.dirty = if held { self.dirty } else { slice.is_some_and(|s| !s.2) };
        if let Some((z0, z1, last)) = slice
            && !last
            && !self.feed.volume
        {
            write_slice(gpu, &mut self.back, &self.world[0].texture, &self.staging.voxels, (w, h, dd), &mut writer, encoder, z0, z1)?;
            self.back_z = z1;
        }
        // Which of the roof and the atlas this upload carries: only the ones the images
        // do not already hold.
        let (slow, boxes) = match frame.staging {
            Some(_) if upload => self.slow.upload_regions(STORE),
            _ => ([false; SLOW_PLANES], Default::default()),
        };
        if upload && let Some(i) = frame.staging {
            self.owed.taken(&self.carried[i]);
        }
        let bytes = frame.staging.filter(|_| upload).map_or(0, |i| {
            image_upload_bytes(&self.params, &self.carried[i], slow, &boxes) as u64
        });
        let batches = u64::from(upload);
        self.frame_uploads[frame.slot] = (bytes, batches);
        self.upload_totals.0 += bytes;
        self.upload_totals.1 += batches;
        // The raster already holds this picture unless something changed it, and the
        // upload only ever comes with a change.
        let redraw = !self.raster_current || self.sunvis.owed();
        self.raster_current = !self.upload_only;
        // RB-UNTANGLE-3: a whole volume still going up in slices owes the frame that flips it.
        if slice.is_some_and(|s| !s.2) || held {
            self.raster_current = false;
        }
        // Upload-only frames (RC-GODOT) keep every upload `redraw` gates and skip the draws.
        let draw = redraw && !self.upload_only;
        self.redrew = draw;
        // This frame's own uniform block, written now and read by the GPU when it runs:
        // `set_params` and `update_weather` only moved `self.params`.
        if upload && let Some(i) = frame.staging {
            if let Some(p) = &mut self.plants {
                p.adopt(i);
            }
            self.drawn_poses = self.pose_tables[i];
            self.posing = self.drawn_poses.posing();
            self.drawn_emit_curves = self.emit_curve_tables[i];
            self.curving = self.drawn_emit_curves.iter().any(|&c| c != 0);
        }
        let mut block = self
            .params
            .uniforms(self.tex_mask, self.vine_on, self.clock, &self.look);
        if self.posing {
            block.poses = pose_rows(&self.drawn_poses, self.clock.time, self.params.s);
        }
        block.vol[3] = self.sunvis.fade();
        block.view[0] = self.view_x;
        block.camera = [self.view_y, self.projection_height as i32, 0, i32::from(self.walk_skip_on)];
        if let Some(h) = &self.highlight {
            let (lo, hi, count, cells) = h.block(self.params.width);
            block.hi_min = lo;
            block.hi_max = hi;
            block.view[1] = count;
            block.hi_k = [h.mix, 0.0, 0.0, 0.0];
            block.hi_cells = cells;
        }
        block.fog_k[1] = self.fog_floor;
        block.clock[3] = self.sky_lift;
        // The emitter table into this frame's own region (GLOW-EASE); the GPU instances' own
        // under the feed (RF-SWITCH 3, `feed_emit`).
        if self.emit_written[frame.slot] != self.emit_version && !self.feed.life {
            emit_table(&self.emit_cells, &mut self.emit_scratch);
        }
        let cap = self.emit_scratch.len() as u32;
        block.view[2] = 0;
        block.view[3] = if self.feed.life { self.feed_emit_view as i32 } else { emit_view(cap, &self.emit_cells) as i32 };
        // The figures go into this slot's buffer now: the sun map is drawn before the walk.
        let p = &self.params;
        let sun_map = if redraw {
            self.figures_dropped += self.figures.prepare(
                gpu,
                encoder,
                &mut writer,
                frame.slot,
                &self.figure_frame,
                p.s,
                p.rise,
                p.base,
                self.view_x,
                p.width * p.s,
                !self.upload_only,
            )? as u64;
            (p.lit && self.figures.has_tiles())
                .then(|| crate::figures::sun_map(p.width, p.height, p.depth, self.look.sun))
                .flatten()
        } else {
            None
        };
        if let Some((fs, fm)) = sun_map {
            block.fig_sun = fs;
            block.fig_map = fm;
        }
        if self.curving {
            let gain = |c: u8| match c {
                0 => 1.0,
                c => self.curve_gain.get(usize::from(c)).copied().unwrap_or(1.0),
            };
            for (row, curves) in block
                .emit_k
                .iter_mut()
                .zip(self.drawn_emit_curves.chunks_exact(4))
            {
                for (g, &c) in row.iter_mut().zip(curves) {
                    *g = gain(c);
                }
            }
        }
        // Never sample a skipped figure pass's stale depth/coverage (including the first
        // frame), or the flat tier's dummy descriptors. Plant shade writes every pixel.
        block.camera[2] = i32::from(self.params.lit && self.plants.is_some())
            | (i32::from(self.params.lit && self.figures.drawing()) << 1);

        if let Some(pl) = &mut self.plants {
            pl.frame_recorded(redraw);
            self.plant_recorded[frame.slot] = true;
        }
        if upload && redraw {
            let i = frame.staging.unwrap();
            let b = &self.staging;
            let carried = &self.carried[i];
            if self.feed.volume {
                // RENDER-FEED: the GPU world composes the volume; what the pack carried counts
                // as up.
                if carried.full && !self.front_complete {
                    self.front_complete = true;
                    self.front_first = Some(frame.slot);
                }
            } else {
            ensure!(
                b.voxels.len() >= if carried.full { self.params.voxel_count() } else { carried.bricks.len() * BRICK_TEXELS },
                "the staging store does not hold what its frame carries"
            );
            if carried.full && let Some((z0, z1, true)) = slice {
                // RB-UNTANGLE-3: the last slice, then the back image over the volume at once.
                let back = self.back.as_ref().expect("a sliced volume has its back image");
                let plane = w as usize * h as usize;
                writer.texture(
                    encoder,
                    &back.texture,
                    wgpu::Origin3d { x: 0, y: 0, z: z0 },
                    extent((w, h, z1 - z0)),
                    4,
                    bytemuck::cast_slice(&b.voxels[z0 as usize * plane..z1 as usize * plane]),
                )?;
                encoder.copy_texture_to_texture(
                    back.texture.as_image_copy(),
                    self.world[0].texture.as_image_copy(),
                    extent((w, h, dd)),
                );
                self.back_z = 0;
                if !self.front_complete {
                    self.front_complete = true;
                    self.front_first = Some(frame.slot);
                }
            } else if carried.full {
                if !self.front_complete {
                    self.front_complete = true;
                    self.front_first = Some(frame.slot);
                }
                writer.texture(
                    encoder,
                    &self.world[0].texture,
                    wgpu::Origin3d::ZERO,
                    extent((w, h, dd)),
                    4,
                    bytemuck::cast_slice(&b.voxels[..self.params.voxel_count()]),
                )?;
            } else {
                let (bw, bh, _) = brick_dims(w, h, dd);
                let boxes: Vec<_> = carried
                    .bricks
                    .iter()
                    .map(|&brick| {
                        let (x, y, z) = (
                            (brick % bw) * BRICK,
                            ((brick / bw) % bh) * BRICK,
                            (brick / (bw * bh)) * BRICK,
                        );
                        let size = ((w - x).min(BRICK), (h - y).min(BRICK), (dd - z).min(BRICK));
                        (wgpu::Origin3d { x, y, z }, extent(size))
                    })
                    .collect();
                writer.bricks(
                    encoder,
                    &self.world[0].texture,
                    4,
                    BRICK,
                    &boxes,
                    bytemuck::cast_slice(&b.voxels[..carried.bricks.len() * BRICK_TEXELS]),
                )?;
            }
            }
            let (cw, ch) = self.params.canopy_extent();
            if slow[PLANE_GLYPHS] {
                // Follow the upload actually recorded, not the newest staged pack. A partial
                // atlas write cannot certify the untouched rows of the live texture.
                self.solid_plant_glyphs = if boxes[PLANE_GLYPHS].is_none() {
                    solid_plant_glyphs(&b.glyphs, self.params.s, self.params.rise)
                } else { 0 };
            }
            let planes: [(bool, usize, (u32, u32, u32), u32, &[u8]); 6] = [
                (slow[PLANE_ROOF], 1, (w, h, dd), 1, &b.roof),
                (
                    slow[PLANE_STYLES],
                    2,
                    (4, MAX_STYLES as u32, 1),
                    16,
                    bytemuck::cast_slice(&b.styles),
                ),
                (
                    slow[PLANE_GLYPHS],
                    3,
                    (
                        self.params.s,
                        (self.params.s + self.params.rise) * MAX_GLYPHS as u32,
                        1,
                    ),
                    1,
                    &b.glyphs,
                ),
                (self.params.lit && slow[PLANE_SKY], 6, (w, h, dd), 1, &b.sky),
                (
                    self.params.lit && slow[PLANE_CANOPY],
                    7,
                    (cw, ch, 1),
                    8,
                    &b.canopy,
                ),
                (
                    self.params.lit && slow[PLANE_GLOW],
                    8,
                    self.params.glow_extent(),
                    4,
                    &b.glow,
                ),
            ];
            for (k, (on, i, size, bytes, data)) in planes.into_iter().enumerate() {
                // SKY-PLANES: the roof and the sky only where they changed, when known.
                let plane = [PLANE_ROOF, PLANE_STYLES, PLANE_GLYPHS, PLANE_SKY, PLANE_CANOPY, PLANE_GLOW][k];
                // RENDER-FEED: the GPU world's own planes never go up from the store.
                let on = on
                    && !(plane == PLANE_ROOF && self.feed.roof)
                    && !(plane == PLANE_SKY && self.feed.sky)
                    && !((plane == PLANE_CANOPY || plane == PLANE_GLOW) && self.feed.life);
                if on && let Some(list) = &boxes[plane] {
                    for bx in list {
                        let at = ((bx.z0 * h + bx.y0) * w + bx.x0) as usize;
                        writer.texture_rows(
                            encoder,
                            &self.world[i].texture,
                            wgpu::Origin3d { x: bx.x0, y: bx.y0, z: bx.z0 },
                            extent((bx.x1 - bx.x0, bx.y1 - bx.y0, bx.z1 - bx.z0)),
                            1,
                            &data[at..],
                            w,
                            h,
                        )?;
                    }
                } else if on {
                    writer.texture(
                        encoder,
                        &self.world[i].texture,
                        wgpu::Origin3d::ZERO,
                        extent(size),
                        bytes,
                        data,
                    )?;
                }
            }
        }
        // WALK-SKIP: the map follows the volume. A frame that writes the volume rebuilds the
        // columns it wrote (all of them while the map is stale); an upload-only frame (the free
        // camera's) leaves it stale for the next walking frame instead.
        let written = (upload && redraw).then(|| frame.staging.map(|i| &self.carried[i])).flatten();
        if self.upload_only {
            if written.is_some() {
                self.walk_skip.invalidate();
            }
        } else {
            self.walk_skip.stage(&mut writer, encoder, written)?;
        }
        if redraw {
            self.sunvis
                .record_upload(&mut writer, encoder, frame.slot)?;
            if let Some(p) = &mut self.plants {
                p.prepare(encoder, &mut writer, frame.slot)?;
            }
        }
        if let Some(t) = &timing {
            t.stamp(encoder, 1);
        }
        let phase = self.capture_day.map(|day| day[0])
            .or_else(|| self.weather_ease.current().map(|weather| weather.day_phase));
        self.world_suns[frame.slot] = ([block.sun[0], block.sun[1], block.sun[2]], phase);
        writer.bytes(
            encoder,
            &self.uniforms,
            self.uniform_stride * frame.slot as u64,
            bytemuck::bytes_of(&block),
        )?;
        if self.emit_written[frame.slot] != self.emit_version && !self.feed.life {
            writer.bytes(
                encoder,
                &self.emit_buffers[frame.slot],
                0,
                bytemuck::cast_slice(&self.emit_scratch),
            )?;
            self.emit_written[frame.slot] = self.emit_version;
        }
        writer.finish(encoder);
        self.last_upload_ms = upload_started.elapsed().as_secs_f64() * 1e3;
        if !draw {
            self.walk_skip.record(encoder);
        }
        let [
            world,
            sky_world,
            sun_world,
            walk_world,
            plant_world,
            figure_world,
        ] = &self.world_groups[frame.slot];
        if draw {
            if let Some(pipeline) = &self.sky_pipeline {
                draw_fullscreen(
                    encoder,
                    pipeline,
                    &sky_world,
                    self.walk_skip.group(),
                    &[colour(&self.backdrop.view, true)],
                );
            }
            self.figures.record_sun(encoder, &sun_world, 0, sun_map);
            if let Some(t) = &timing {
                t.stamp(encoder, 8);
            }
            // Its cost is the walk's (stamps 8 to 4).
            self.walk_skip.record(encoder);
            let weather =
                self.weather_pipeline.is_some() && weather_drawn(&self.look, &self.params);
            let plant_light = block.view[3] as u32 & EMIT_PLANTS != 0;
            let index =
                4 * usize::from(plant_light) + 2 * usize::from(weather) + usize::from(self.posing);
            let emission = self.bloom.as_ref().map(|b| &b.emission);
            let mut attachments = vec![colour(&self.raster.view, true)];
            attachments.push(emission.and_then(|v| colour(v, true)));
            attachments.push(colour(&self.figures.walk_depth.view, true));
            if let Some(diag) = &self.walk_diag {
                attachments.push(colour(&diag.view, true));
            }
            let walk = self.walk[index]
                .as_ref()
                .or_else(|| self.walk[index & 2].as_ref())
                .expect("plain walk exists for this depth mode");
            draw_fullscreen(encoder, walk, &walk_world, self.walk_skip.group(), &attachments);
            if let Some(diag) = &mut self.walk_diag {
                diag.record(encoder, (self.view_x, self.view_y), self.params.s);
            }
            if let Some(t) = &timing {
                t.stamp(encoder, 4);
            }
            let p = &self.params;
            let geom = (p.s, p.rise, p.base);
            if let Some(pl) = &self.plants {
                pl.record_vis(
                    encoder,
                    &world,
                    0,
                    geom,
                    self.view_x,
                    p.drape_cords.reach(p.s),
                );
                if let Some(t) = &timing {
                    t.stamp(encoder, 6);
                    t.stamp(encoder, 9);
                }
                pl.record_shade(
                    encoder,
                    &plant_world,
                    0,
                    &self.raster.view,
                    emission,
                    geom,
                    self.view_x,
                );
            }
            if let Some(t) = &timing {
                if self.plants.is_none() {
                    t.stamp(encoder, 6);
                    t.stamp(encoder, 9);
                }
                t.stamp(encoder, 7);
            }
            self.figures.record(
                encoder,
                &figure_world,
                0,
                &self.raster.view,
                emission,
                p.s,
                p.rise,
            );
            if let Some(t) = &timing {
                t.stamp(encoder, 5);
                t.stamp(encoder, 10);
            }
            if weather {
                draw_fullscreen(
                    encoder,
                    self.weather_pipeline.as_ref().unwrap(),
                    &world,
                    self.walk_skip.group(),
                    &[colour(&self.raster.view, false)],
                );
            }
            if let Some(t) = &timing {
                t.stamp(encoder, 11);
            }
            if let Some(b) = &self.bloom {
                if p.bloom > 0.0 {
                    b.record(encoder, p, &self.raster.view);
                }
            }
        }
        if let Some(t) = &timing {
            if !draw {
                for i in 4..12 {
                    t.stamp(encoder, i);
                }
            }
            t.stamp(encoder, 2);
        }
        if let Some(target) = target {
            let present = match self.present.entry(target.format) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(PresentPass::new(gpu, target.format)?)
                }
            };
            let shown = present.record(
                gpu,
                encoder,
                &self.raster.view,
                target.view,
                target.transform,
            );
            ensure!(shown, "present recording failed");
            *self.present_frames.back_mut().unwrap() = Some(target.format);
        }
        if let Some(t) = timing {
            t.stamp(encoder, 3);
            self.timing.finish(encoder, t);
        }
        Ok(())
    }
    pub fn read_raster(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        super::headless::read_texture(gpu, &self.raster.texture)
    }
    pub fn destroy(&mut self, _gpu: &Gpu) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.raster.texture.destroy();
        self.backdrop.texture.destroy();
        self.dummy_colour.texture.destroy();
        self.dummy_depth.texture.destroy();
        for plane in &self.world {
            plane.texture.destroy();
        }
        if let Some(b) = self.back.take() {
            b.texture.destroy();
        }
        self.sunvis.texture.destroy();
        if let Some(b) = &mut self.bloom {
            b.destroy();
        }
        self.figures.destroy();
        if let Some(p) = &mut self.plants {
            p.destroy();
        }
        self.present.clear();
        self.walk.clear();
        self.sky_pipeline = None;
        self.weather_pipeline = None;
        self.staging = Staging {
            voxels: Vec::new(),
            held: Vec::new(),
            roof: Vec::new(),
            styles: Vec::new(),
            glyphs: Vec::new(),
            sky: Vec::new(),
            canopy: Vec::new(),
            glow: Vec::new(),
        };
        self.staging_whole = None;
        self.store_of = None;
        self.held_of = None;
    }
}
fn colour(view: &wgpu::TextureView, clear: bool) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: if clear {
                wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
            } else {
                wgpu::LoadOp::Load
            },
            store: wgpu::StoreOp::Store,
        },
    })
}
fn draw_fullscreen(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    world: &wgpu::BindGroup,
    skip: &wgpu::BindGroup,
    attachments: &[Option<wgpu::RenderPassColorAttachment<'_>>],
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("voxel fullscreen"),
        color_attachments: attachments,
        depth_stencil_attachment: None,
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, world, &[0]);
    pass.set_bind_group(1, skip, &[]);
    pass.draw(0..3, 0..1);
}
impl FrameSource for VoxelRenderer {
    type Frame<'a> = ();
    fn raster_size(&self) -> (u32, u32) {
        (self.params.raster_w, self.params.raster_h)
    }
    fn raster_texture(&self) -> &wgpu::Texture {
        &self.raster.texture
    }
    fn raster_view(&self) -> &wgpu::TextureView {
        &self.raster.view
    }
    fn record_frame(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        _frame: (),
        target: Option<TargetSlot<'_>>,
    ) -> Result<()> {
        self.record(gpu, encoder, target)
    }
    fn frame_retired(&mut self) {
        self.retire_frame();
    }
    fn frame_discarded(&mut self) {
        self.discard_frame();
    }
    fn frames_in_flight(&self) -> usize {
        self.frames_in_flight()
    }
    fn frame_capacity(&self) -> usize {
        STAGING_RING
    }
    fn gpu_ms(&self, gpu: &Gpu) -> f64 {
        self.gpu_split(gpu).map_or(f64::NAN, |t| t.iter().sum())
    }
    fn redrew_last(&self) -> bool {
        self.redrew
    }
    fn content_version(&self) -> Option<u64> {
        Some(self.version)
    }
}

impl VoxelRenderer {
    pub fn gpu_split(&self, gpu: &Gpu) -> Option<[f64; 3]> {
        let t = self.timing.stamps()?;
        let ns = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        Some([
            t[1].wrapping_sub(t[0]) as f64 * ns,
            t[2].wrapping_sub(t[1]) as f64 * ns,
            t[3].wrapping_sub(t[2]) as f64 * ns,
        ])
    }
    pub fn figure_gpu_ms(&self, gpu: &Gpu) -> Option<f64> {
        let t = self.timing.stamps()?;
        Some(t[5].wrapping_sub(t[4]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6)
    }
    /// APP-PERF-4K (a measurement only): the fixed view's sky and sun (slot 1 to 8), its
    /// figures (7 to 5) and its bloom (11 to 2), from the last retired frame's stamps.
    pub fn stage_gpu_ms(&self, gpu: &Gpu) -> Option<[f64; 3]> {
        let t = self.timing.stamps()?;
        let ns = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        Some([
            t[8].wrapping_sub(t[1]) as f64 * ns,
            t[5].wrapping_sub(t[7]) as f64 * ns,
            t[2].wrapping_sub(t[11]) as f64 * ns,
        ])
    }
    pub fn weather_gpu_ms(&self, gpu: &Gpu) -> Option<f64> {
        let t = self.timing.stamps()?;
        Some(t[11].wrapping_sub(t[10]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6)
    }
    pub fn walk_plant_gpu_ms(&self, gpu: &Gpu) -> Option<(f64, f64)> {
        let t = self.timing.stamps()?;
        let ns = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        Some((
            t[4].wrapping_sub(t[8]) as f64 * ns,
            if self.plants.is_some() {
                t[6].wrapping_sub(t[4]).wrapping_add(t[7].wrapping_sub(t[9])) as f64 * ns
            } else {
                0.0
            },
        ))
    }
}

/// SKY-PLANES-TESTS: the roof's and the sky's box uploads on a device.
#[cfg(test)]
#[path = "voxel_sky_planes_upload_tests.rs"]
mod sky_planes_upload_tests;

/// UPLOAD-RING: the one staging store and the frame-sized ring on a device.
#[cfg(test)]
#[path = "voxel_upload_ring_tests.rs"]
mod upload_ring_tests;

/// UPLOAD-RING-TESTS: independent tests of the ring and the one store on a device.
#[cfg(test)]
#[path = "voxel_upload_ring_indep_tests.rs"]
mod upload_ring_indep_tests;

impl VoxelRenderer {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    pub fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.world"), &self.world);
        crate::memory::vec(
            visit,
            &format!("{path}.plant_recorded"),
            &self.plant_recorded,
        );
        crate::memory::vec(visit, &format!("{path}.walk"), &self.walk);
        crate::memory::vec(visit, &format!("{path}.carried"), &self.carried);
        crate::memory::vec(visit, &format!("{path}.frame_uploads"), &self.frame_uploads);
        crate::memory::vec(visit, &format!("{path}.pose_tables"), &self.pose_tables);
        crate::memory::vec(
            visit,
            &format!("{path}.emit_curve_tables"),
            &self.emit_curve_tables,
        );
        crate::memory::vec(visit, &format!("{path}.curve_gain"), &self.curve_gain);
        crate::memory::vec(visit, &format!("{path}.emit_cells"), &self.emit_cells);
        crate::memory::vec(visit, &format!("{path}.emit_scratch"), &self.emit_scratch);
        crate::memory::vec(visit, &format!("{path}.emit_buffers"), &self.emit_buffers);
        crate::memory::vec(visit, &format!("{path}.emit_written"), &self.emit_written);
        crate::memory::vec(visit, &format!("{path}.world_groups"), &self.world_groups);
        crate::memory::deque(
            visit,
            &format!("{path}.present_frames"),
            &self.present_frames,
        );
        crate::memory::map(
            visit,
            &format!("{path}.present.payload_lower_bound"),
            &self.present,
        );
        self.ring.cpu_heap_bytes(&format!("{path}.ring"), visit);
        self.slow.cpu_heap_bytes(&format!("{path}.slow"), visit);
        self.owed.cpu_heap_bytes(&format!("{path}.owed"), visit);
        self.uploads
            .cpu_heap_bytes(&format!("{path}.uploads"), visit);
        self.figures
            .cpu_heap_bytes(&format!("{path}.figures"), visit);
        self.staging
            .cpu_heap_bytes(&format!("{path}.staging"), visit);
        for c in &self.carried {
            c.cpu_heap_bytes(&format!("{path}.carried.items"), visit);
        }
        if let Some(p) = &self.plants {
            p.cpu_heap_bytes(&format!("{path}.plants"), visit);
        }
        crate::memory::vec(
            visit,
            &format!("{path}.figure_frame.figures"),
            &self.figure_frame.figures,
        );
        crate::memory::vec(
            visit,
            &format!("{path}.figure_frame.palette"),
            &self.figure_frame.palette,
        );
        crate::memory::vec(
            visit,
            &format!("{path}.figure_frame.bones"),
            &self.figure_frame.bones,
        );
    }
}

impl Staging {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.voxels"), &self.voxels);
        crate::memory::vec(visit, &format!("{path}.held"), &self.held);
        crate::memory::vec(visit, &format!("{path}.roof"), &self.roof);
        crate::memory::vec(visit, &format!("{path}.styles"), &self.styles);
        crate::memory::vec(visit, &format!("{path}.glyphs"), &self.glyphs);
        crate::memory::vec(visit, &format!("{path}.sky"), &self.sky);
        crate::memory::vec(visit, &format!("{path}.canopy"), &self.canopy);
        crate::memory::vec(visit, &format!("{path}.glow"), &self.glow);
    }
}

impl VoxelRenderer {
    /// Driver-owned mapped upload buffers, separate from observable Rust heap.
    pub fn mapped_upload_bytes(&self) -> u64 {
        self.uploads.mapped_upload_bytes()
    }

    /// Observable base textures and buffers, including mapped uploads. This is a
    /// lower bound on device storage: geometry passes, bloom, driver alignment,
    /// pipelines and acceleration structures are excluded, never silently estimated.
    pub fn device_storage_lower_bound(&self) -> u64 {
        let textures = self.world.iter().chain([
            &self.raster,
            &self.backdrop,
            &self.dummy_colour,
            &self.dummy_depth,
        ]);
        let texture_bytes: u64 = textures.map(|p| {
            let t = &p.texture;
            let (bw, bh) = t.format().block_dimensions();
            u64::from(t.width().div_ceil(bw))
                * u64::from(t.height().div_ceil(bh))
                * u64::from(t.depth_or_array_layers())
                * u64::from(t.format().block_copy_size(None).unwrap_or(0))
        }).sum();
        texture_bytes + self.uniforms.size()
            + self.emit_buffers.iter().map(wgpu::Buffer::size).sum::<u64>()
            + self.walk_skip.bytes()
            + self.mapped_upload_bytes()
    }
}

#[cfg(test)]
#[path = "strip_lazy_tests.rs"]
mod strip_lazy_tests;
