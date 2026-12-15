//! Development free-camera temporal resolve (TAA-PROTO, TAA-2): one sample a pixel, its
//! position moved by a Halton(2,3) cycle, and one compute pass over buffers the frame already
//! made. The scene is drawn once, jittered: the surface (and so a pick) is the jittered
//! frame's nearest sample (at native size, within half a pixel on either axis). The resolve runs on the world's colour after
//! the water and life passes and before the atmosphere, so the sky, the weather (rain
//! streaks), the particles and the bloom are drawn after it from the centred camera and never
//! enter history. History is linear colour plus a word of facts about it (`temporal.wgsl`).
//!
//! What history trusts, from what the renderer knows exactly (not colour disagreement):
//! - **the camera**: bit-for-bit unchanged, a pixel's history is its own (no reprojection);
//!   moved, the centred cameras reproject it by depth, the previous one carried by whole laps
//!   across the world's wrap seam. A cut (an explicit one, a jump or turn past the knobs, a
//!   resize, a load, a rebind, a changed setting or a different sun path) starts history cold.
//! - **surface**: moving taps must agree on the terrain face and its plane, or the life
//!   kind and its depth. A stationary footprint spanning planes integrates normally but
//!   cannot lend its colour to a moving camera. Zoom magnification also limits each tap.
//! - **stillness**: on an unchanged camera a pixel averages one whole jitter cycle exactly,
//!   then holds (each new sample weighs `1 / still_frames` at native size). Upsampling
//!   accumulates by sample proximity in output pixels, reserving one byte of facts for mass.
//! - **the life clock**: while the frame clock holds, animals, plants and water are as still as
//!   the terrain. While it runs, an animal pixel takes its sample alone and is never history
//!   (so nothing trails behind it), and plant and water pixels keep a short history
//!   (`live_frames`), the water's clamped to its 3x3 neighbourhood.
//! - **a change on a still camera** (a moving sun shadow, wetting, an edit at the same depth):
//!   a sample outside the pixel's own jitter-cycle luma envelope by `change` restarts it.
//!
//! FSR-PORT (from the fsr-spike trial): with [`FsrSettings`] the same jittered frame is
//! resolved by AMD's FSR 3.1 upscaler instead (`fsr_game.rs`), from camera motion by depth and
//! a reactive mask over plants and figures while the life clock runs; the jitter, the cuts and
//! the slot are this module's.
//!
//! GLOW-EDGE (Wrysk 2026-12-13, the glow flickering under Smooth): under either resolve the
//! glow the bloom is made from (each surface sample's emitter light) is resolved too, by this
//! module's own pass and rules into a history of its own ([`Resolve::glow`]), as an ordinary
//! game makes its bloom from the anti-aliased picture. The bloom took the frame's nearest
//! jittered sample, so its halo and the crisp emitter's edge moved with the jitter.
use super::{CS, CoreView, Gpu, Image, SunPath, compute, entry, float2d, group, image, layout, sampled, storage, uniform};

/// FSR-PORT: the inputs particular to the FSR resolve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FsrSettings {
    /// RCAS sharpening, 0..=1; zero bypasses RCAS.
    pub sharpness: f32,
    /// FSR-ON (`[light] fsr_reactive`): the reactive mask's value, 0..=1, on surfaces that may
    /// move with no motion vector (figure layers, water, plants without a velocity) while the
    /// life clock runs.
    pub reactive: f32,
    /// View space is in voxels; FSR judges disocclusion distances in metres.
    pub meters_per_voxel: f32,
    /// PLANT-MV (`[light] fsr_motion`): the swaying plants write where each of their pixels
    /// was last picture into a velocity target FSR's motion takes ([`ObjectMotion`]), and their
    /// pixels lose the reactive mask; off, the trial's camera motion alone.
    pub object_motion: bool,
}

/// PLANT-MV: what the plant pass needs to write a pixel's motion into the velocity target:
/// last picture's centred view-projection and bend (carried across the wrap seam, the
/// resolve's own), this picture's jitter (scene pixels), whether the camera is bit-for-bit
/// unchanged, and whether there is a last picture at all (not a cut).
pub(super) struct ObjectMotion<'a> {
    pub velocity: &'a wgpu::TextureView,
    pub previous: [[f32; 4]; 4],
    pub bend_prev: [f32; 4],
    pub jitter: [f32; 2],
    pub still: bool,
    pub history: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Output pixels per scene pixel along either axis (1..=2).
    pub render_ratio: f32,
    /// The jitter cycle's length, frames.
    pub period: u32,
    /// On an unchanged camera, once a cycle is in: a new sample weighs `1 / still_frames`.
    pub still_frames: f32,
    /// While the camera moves: at most this many frames of history (weight `1 / move_frames`).
    pub move_frames: f32,
    /// Plants and water while the life clock runs: at most this many frames.
    pub live_frames: f32,
    /// Relative view-depth slack of the depth test.
    pub depth_tolerance: f32,
    /// Relative square-root luma slack beyond a stationary pixel's learned jitter range.
    pub change: f32,
    /// A history tap magnified past this (its footprint over the pixel's) is dropped.
    pub zoom_limit: f32,
    /// How a moving camera reads history between texels: 0 bilinear, 1 Catmull-Rom (kept
    /// inside its four nearest texels' range; used where all four hold).
    pub history_filter: f32,
    /// Eye travel (voxels) or turn (degrees) in one frame that starts history cold.
    pub cut_distance: f32,
    pub cut_angle: f32,
}

/// Scene dimensions, rounded independently so odd output sizes keep their framing.
pub(super) fn scene_size(output: (u32, u32), ratio: f32) -> (u32, u32) {
    let dim = |n: u32| (n as f32 / ratio.clamp(1., 2.)).round().max(1.) as u32;
    (dim(output.0), dim(output.1))
}

/// Nearest jittered scene texel at an output pixel centre, as in temporal.wgsl.
pub(super) fn sample_at(pixel: (u32, u32), output: (u32, u32), scene: (u32, u32), jitter: [f32; 2]) -> (u32, u32) {
    if output == scene { return pixel; }
    let at = |p: u32, o: u32, s: u32, j: f32| (((p as f32 + 0.5) * s as f32 / o as f32 - j) as u32).min(s - 1);
    (at(pixel.0, output.0, scene.0, jitter[0]), at(pixel.1, output.1, scene.1, jitter[1]))
}

impl Settings {
    /// Keep roughly the same number of jitter visits per output pixel at every ratio.
    pub fn phases(self) -> u32 {
        let ratio = self.render_ratio.clamp(1., 2.);
        ((self.period.max(1) as f32 * ratio * ratio).round() as u32).max(1)
    }
}

fn radical_inverse(mut n: u32, base: u32) -> f32 {
    let mut f = 1.;
    let mut x = 0.;
    while n != 0 {
        f /= base as f32;
        x += (n % base) as f32 * f;
        n /= base;
    }
    x
}

/// The cycle's offset for frame `phase` (0..period), pixels, centred on zero.
pub fn jitter(phase: u32) -> [f32; 2] {
    [radical_inverse(phase + 1, 2) - 0.5, radical_inverse(phase + 1, 3) - 0.5]
}

/// Shift the integration point in both representations of the projection. Clip-space
/// translation has the opposite sign from the shift of a ray's sample in pixel space.
pub fn shift(mut view: CoreView, size: (u32, u32), j: [f32; 2]) -> CoreView {
    let r = &mut view.rays;
    for k in 0..3 {
        r.origin[k] += j[0] * r.origin_x[k] + j[1] * r.origin_y[k];
        r.dir[k] += j[0] * r.dir_x[k] + j[1] * r.dir_y[k];
    }
    for col in &mut view.view_proj {
        col[0] -= 2. * j[0] / size.0 as f32 * col[3];
        col[1] += 2. * j[1] / size.1 as f32 * col[3];
    }
    view
}

/// `prev` carried by whole laps of the wrap (`laps`: the ring's width, the torus's depth or 0)
/// to the lap `view` is on: the same world, so its history reprojects instead of going cold.
pub fn carry_laps(mut prev: CoreView, view: &CoreView, laps: [f32; 2]) -> CoreView {
    for (axis, lap) in [(0usize, laps[0]), (2, laps[1])] {
        if lap <= 0. { continue; }
        let n = ((view.eye[axis] - prev.eye[axis]) / lap).round();
        if n == 0. { continue; }
        let d = n * lap;
        prev.eye[axis] += d;
        prev.rays.origin[axis] += d;
        // PLANT-MV: the bend's focus is a ground point too (x, z).
        prev.bend.at[axis / 2] += d;
        // The point p of this lap is p - d of the previous one: M'(p) = M(p - d).
        for r in 0..4 {
            prev.view_proj[3][r] -= prev.view_proj[axis][r] * d;
        }
    }
    prev
}

/// A view's footprint scale: for perspective, world size of a pixel a voxel of view depth;
/// for parallel rays, world size of a pixel. And whether it is perspective.
fn footprint(v: &CoreView, size: (u32, u32)) -> (f32, bool) {
    let r = &v.rays;
    let len = |a: [f32; 3]| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if len(r.dir_x) > 0. {
        let c: Vec<f32> = (0..3).map(|k| r.dir[k] + 0.5 * size.0 as f32 * r.dir_x[k] + 0.5 * size.1 as f32 * r.dir_y[k]).collect();
        let along = (0..3).map(|k| c[k] * v.forward[k]).sum::<f32>().max(1e-9);
        (len(r.dir_x) / along, true)
    } else {
        (len(r.origin_x), false)
    }
}

/// The facts one frame's resolve needs beside its view.
#[derive(Clone, Copy, Debug)]
pub struct FrameFacts {
    pub size: (u32, u32),
    pub settings: Settings,
    pub epoch: u64,
    pub sun: SunPath,
    /// The ring's width and the torus's depth (0 on a ring), voxels.
    pub laps: [f32; 2],
    /// The life clock (animals, plant sway, water) moved since the last frame.
    pub life_moves: bool,
    /// The layered meadow wind advanced on the separate fine presentation clock.
    pub meadow_moves: bool,
    pub life_drawn: bool,
}

#[derive(Clone)]
pub(super) struct Pipelines {
    pipe: wgpu::ComputePipeline,
    /// GLOW-EDGE: the same pass resolving the surface's glow (`GLOW_PASS`).
    glow_pipe: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
}

/// All other bindings live as long as the resolve. Each history direction needs
/// its own group, even when both read the very same scene.
struct FrameBindings {
    colour: wgpu::TextureView,
    surface: wgpu::TextureView,
    occluder: wgpu::TextureView,
    sensor: wgpu::Buffer,
    groups: [Option<wgpu::BindGroup>; 2],
}

pub(super) struct Resolve {
    /// The picture size its history is.
    pub(super) size: (u32, u32),
    pub(super) coverage: Image,
    /// SENSOR: the sensor view's record's placeholder while it is off (16 bytes, never written).
    sensor_none: wgpu::Buffer,
    /// The game's own resolve, or FSR's.
    mode: Mode,
    /// GLOW-EDGE: the glow's resolve and history (the game's own, under either mode).
    glow: Own,
    params: wgpu::Buffer,
    phase: u32,
    scene_changed: bool,
    pub(super) jitter: [f32; 2],
    /// Frames the camera has been unchanged, saturating.
    still: u32,
    previous: Option<(CoreView, Settings, u64)>,
    /// The selected sun and whether it used hardware rays in the previous resolve.
    previous_sun: Option<(SunPath, bool)>,
    rows: [[f32; 4]; PARAM_ROWS],
    /// FSR-PORT: the frame's far distance (the rays' reach, voxels) and vertical field of view
    /// (radians), for FSR's depth linearisation.
    lens: [f32; 2],
    /// PLANT-MV: this frame's bend and the previous one's carried to its lap
    /// (`horizon::Bend::row`), for the motion FSR takes.
    bends: [[f32; 4]; 2],
}

enum Mode {
    Own(Own),
    Fsr(Box<super::fsr_game::GameResolve>),
}

/// The game's own resolve: its two histories and their groups.
struct Own {
    pipes: Pipelines,
    counts: super::super::work_count::WorkCounter,
    colour: [Image; 2],
    meta: [Image; 2],
    output: [wgpu::BindGroup; 2],
    frames: Option<FrameBindings>,
    read: usize,
}

/// `temporal.wgsl`'s `Params`, in rows of four floats.
const PARAM_ROWS: usize = 16;

/// The resolve's WGSL: SENSOR's read of the sensor view's marks (`rcore_sensor_mark.wgsl`),
/// then `temporal.wgsl`.
pub(crate) fn source() -> String {
    format!("{}\n{}", super::sensor::MARK, include_str!("temporal.wgsl"))
}

impl Pipelines {
    pub(super) fn build(gpu: &Gpu) -> Self {
        use wgpu::{TextureFormat as F, TextureViewDimension::D2};
        let layout = layout(gpu, "temporal", &[
            entry(0, sampled(wgpu::TextureSampleType::Float { filterable: true }, D2), CS), entry(1, sampled(wgpu::TextureSampleType::Uint, D2), CS),
            entry(2, sampled(wgpu::TextureSampleType::Float { filterable: true }, D2), CS),
            entry(3, sampled(wgpu::TextureSampleType::Uint, D2), CS),
            entry(4, storage(F::Rgba16Float, D2), CS), entry(5, storage(F::Rg32Uint, D2), CS),
            entry(6, uniform(false), CS), super::super::work_count::layout_entry(7, CS),
            entry(8, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), CS),
            entry(9, sampled(wgpu::TextureSampleType::Float { filterable: true }, D2), CS), entry(10, float2d(), CS),
            entry(11, super::storage_buffer(true), CS),
        ]);
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("temporal history"), mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("temporal resolve"), source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let pipe = compute(gpu, "temporal resolve", &module, "resolve", &[Some(&layout)], &[]);
        let glow_pipe = compute(gpu, "temporal glow resolve", &module, "resolve", &[Some(&layout)], &[("GLOW_PASS", 1.0)]);
        Self { pipe, glow_pipe, sampler, layout }
    }
}

impl Resolve {
    /// The resolve for a `size` picture of a `scene`-sized frame: the game's own (`fsr` `None`)
    /// or FSR's. Fails only where FSR cannot run on the device.
    pub fn new(gpu: &Gpu, size: (u32, u32), scene: (u32, u32), display: &wgpu::BindGroupLayout, pipes: &Pipelines,
        fsr: Option<FsrSettings>) -> anyhow::Result<Self> {
        use wgpu::{TextureFormat as F, TextureUsages as U};
        let mode = match fsr {
            None => Mode::Own(Own::new(gpu, size, display, pipes)),
            Some(settings) => Mode::Fsr(Box::new(super::fsr_game::GameResolve::new(gpu, scene, size, display, settings)?)),
        };
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("temporal cameras"), size: PARAM_ROWS as u64 * 16, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let coverage = image(gpu, "temporal figure coverage", (scene.0, scene.1, 1),
            wgpu::TextureDimension::D2, F::R8Unorm, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let glow = Own::new(gpu, size, display, pipes);
        let sensor_none = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("temporal sensor record (none)"), size: 16, usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false,
        });
        Ok(Self { size, coverage, sensor_none, mode, glow, params, phase: 0,
            scene_changed: false, jitter: [0.; 2], still: 0, previous: None,
            previous_sun: None, rows: [[0.; 4]; PARAM_ROWS], lens: [0.; 2], bends: [[0.; 4]; 2] })
    }

    /// FSR-PORT: FSR's settings when this resolve is FSR's.
    pub(super) fn fsr(&self) -> Option<FsrSettings> {
        match &self.mode { Mode::Own(_) => None, Mode::Fsr(r) => Some(r.settings) }
    }

    /// PLANT-MV: the velocity target and the facts the plant pass writes it from, after
    /// [`Self::begin`]; `None` unless this resolve is FSR's with object motion on.
    pub(super) fn object_motion(&self) -> Option<ObjectMotion<'_>> {
        let Mode::Fsr(r) = &self.mode else { return None };
        let velocity = r.velocity()?;
        let r = &self.rows;
        Some(ObjectMotion { velocity, previous: [r[0], r[1], r[2], r[3]], bend_prev: self.bends[1],
            jitter: [r[15][0], r[15][1]], still: r[14][0] != 0., history: r[14][2] != 0. })
    }

    /// PLANT-MV's tests: FSR's velocity target and the motion it took (FSR's resolve only).
    #[cfg(test)]
    pub(super) fn fsr_motion_targets(&self) -> Option<(Option<&wgpu::Texture>, &wgpu::Texture)> {
        match &self.mode { Mode::Fsr(r) => Some(r.motion_targets()), Mode::Own(_) => None }
    }

    /// FSR-ON's tests: the reactive mask FSR took (FSR's resolve only).
    #[cfg(test)]
    pub(super) fn fsr_reactive_target(&self) -> Option<&wgpu::Texture> {
        match &self.mode { Mode::Fsr(r) => Some(r.reactive_target()), Mode::Own(_) => None }
    }

    /// PLANT-MV: clear the velocity target to "nobody wrote" (nothing without one).
    pub(super) fn clear_velocity(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Mode::Fsr(r) = &self.mode { r.clear_velocity(encoder); }
    }

    /// The game's resolve's work counter (FSR's work is not counted).
    pub(super) fn counts(&self) -> Option<&super::super::work_count::WorkCounter> {
        match &self.mode { Mode::Own(r) => Some(&r.counts), Mode::Fsr(_) => None }
    }

    /// Keep the allocated history and continue the jitter cycle after a terrain edit.
    pub(super) fn invalidate_scene(&mut self) {
        self.scene_changed = true;
    }

    /// The frame's jittered view; its parameters are kept for [`Self::record`].
    pub fn begin(&mut self, view: CoreView, f: FrameFacts) -> CoreView {
        let s = f.settings;
        let previous = self.previous.filter(|_| self.previous_sun.is_some_and(|(sun, _)| sun == f.sun))
            .map(|(p, ps, pe)| (carry_laps(p, &view, f.laps), ps, pe)).filter(|(p, ps, pe)| {
            let distance: f32 = (0..3).map(|k| (p.eye[k] - view.eye[k]).powi(2)).sum();
            let cosine: f32 = (0..3).map(|k| p.forward[k] * view.forward[k]).sum();
            *ps == s && *pe == f.epoch && p.slice == view.slice && (p.rays.dir_x == [0.; 3]) == (view.rays.dir_x == [0.; 3])
                && distance <= s.cut_distance.powi(2) && cosine >= s.cut_angle.to_radians().cos()
        });
        let still = previous.is_some_and(|(p, _, _)| p.rays == view.rays && p.view_proj == view.view_proj);
        self.still = if still && !self.scene_changed { self.still.saturating_add(1) } else { 0 };
        let scene = scene_size(f.size, s.render_ratio);
        let period = s.phases();
        let j = if previous.is_none() { self.phase = 0; [0.; 2] } else {
            self.phase = (self.phase + 1) % period;
            jitter(self.phase)
        };
        let p = previous.map_or(view, |(p, _, _)| p);
        let (px_now, persp) = footprint(&view, f.size);
        let (px_prev, _) = footprint(&p, f.size);
        let rcp = |x: f32| 1. / x.max(1.);
        let row = |v: [f32; 3], w: f32| [v[0], v[1], v[2], w];
        let r = &view.rays;
        // History lives on the fixed output grid: the centred ray at the sample's depth carries
        // the pixel's centre into the previous camera.
        self.rows = [
            p.view_proj[0], p.view_proj[1], p.view_proj[2], p.view_proj[3],
            row(r.origin, s.change), row(r.origin_x, s.zoom_limit), row(r.origin_y, s.history_filter), row(r.dir, f32::from(f.meadow_moves)),
            row(r.dir_x, 0.), row(r.dir_y, 0.),
            row(view.forward, px_prev / px_now.max(1e-12)), row(p.eye, f32::from(persp)), row(p.forward, self.still.min(1 << 20) as f32),
            [rcp(s.still_frames), rcp(s.move_frames), rcp(s.live_frames), s.depth_tolerance],
            [f32::from(still), f32::from(f.life_moves), f32::from(previous.is_some() && !self.scene_changed), period as f32],
            [j[0], j[1], f32::from(f.life_drawn), 0.],
        ];
        self.lens = [view.rays.reach, 2. * (0.5 * f.size.1 as f32 * px_now).atan()];
        self.bends = [view.bend.row(), p.bend.row()];
        self.scene_changed = false;
        self.previous = Some((view, s, f.epoch));
        self.jitter = j;
        let mut low = view;
        let sx = f.size.0 as f32 / scene.0 as f32;
        let sy = f.size.1 as f32 / scene.1 as f32;
        for k in 0..3 {
            low.rays.origin_x[k] *= sx;
            low.rays.dir_x[k] *= sx;
            low.rays.origin_y[k] *= sy;
            low.rays.dir_y[k] *= sy;
        }
        shift(low, scene, j)
    }

    /// The colour this frame resolved (after [`Self::record`]), linear with the core's sky share
    /// in alpha: what the atmosphere reads in place of the world's colour.
    pub fn resolved(&self) -> &Image {
        match &self.mode { Mode::Own(r) => &r.colour[r.read], Mode::Fsr(r) => &r.result }
    }

    /// GLOW-EDGE: the glow this frame resolved (after [`Self::record`]), linear times its glow
    /// strength: what the atmosphere sends the bloom in place of the frame's samples.
    pub fn glow(&self) -> &Image {
        &self.glow.colour[self.glow.read]
    }

    /// The display group of [`Self::resolved`] (a picture without the atmosphere).
    pub fn display(&self) -> &wgpu::BindGroup {
        match &self.mode { Mode::Own(r) => &r.output[r.read], Mode::Fsr(r) => &r.display }
    }

    /// Resolve `src` (the world's jittered colour) with `surface` into the other history.
    /// SENSOR: `sensor` the sensor view's record this frame (`None`: off), whose marked pixels
    /// (the patch's) FSR takes as reactive and the game's resolve takes alone while the camera
    /// or the life clock moves.
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &Image, surface: &Image,
        plant_occluder: Option<&wgpu::TextureView>, sensor: Option<&wgpu::Buffer>, sun: (SunPath, bool), counting: bool) -> anyhow::Result<()> {
        if self.previous_sun.replace(sun) != Some(sun) {
            // A failed map allocation or newly ready hardware rays can change the sun after begin.
            // Use the sample already drawn and start the history again from it.
            self.rows[14][2] = 0.0;
            self.still = 0;
            self.phase = 0;
        }
        self.rows[15][3] = f32::from(plant_occluder.is_some());
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&self.rows));
        let occluder = plant_occluder.unwrap_or(&self.coverage.view);
        let sensor = sensor.unwrap_or(&self.sensor_none);
        let frame = Frame { src, surface, occluder, sensor, params: &self.params, coverage: &self.coverage.view, size: self.size };
        match &mut self.mode {
            Mode::Own(r) => r.record(gpu, encoder, &frame, false, counting),
            Mode::Fsr(r) => r.record(gpu, encoder, src, surface, sensor, &self.rows, self.lens, self.bends, counting)?,
        }
        self.glow.record(gpu, encoder, &frame, true, false);
        Ok(())
    }
}

/// One frame's inputs to [`Own::record`].
struct Frame<'a> {
    src: &'a Image,
    surface: &'a Image,
    occluder: &'a wgpu::TextureView,
    sensor: &'a wgpu::Buffer,
    params: &'a wgpu::Buffer,
    coverage: &'a wgpu::TextureView,
    size: (u32, u32),
}

impl Own {
    /// Resolve the frame's colour (`glow` false) or its glow into the other history.
    fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, f: &Frame, glow: bool, counting: bool) {
        let r = self;
        r.counts.set(gpu, counting);
        r.counts.begin(gpu);
        let write = 1 - r.read;
        // The targets are owned by the scene, not this resolve. Replace both directions
        // together when any target changes so old images don't stay alive across a resize.
        if r.frames.as_ref().is_none_or(|b|
            b.colour != f.src.view || b.surface != f.surface.view || b.occluder != *f.occluder || b.sensor != *f.sensor
        ) {
            r.frames = Some(FrameBindings {
                colour: f.src.view.clone(), surface: f.surface.view.clone(), occluder: f.occluder.clone(),
                sensor: f.sensor.clone(), groups: [None, None],
            });
        }
        let groups = &mut r.frames.as_mut().unwrap().groups;
        let bind: &wgpu::BindGroup = groups[r.read].get_or_insert_with(|| {
            let tv = wgpu::BindingResource::TextureView;
            group(gpu, "temporal frame", &r.pipes.layout, &[
                (0, tv(&f.src.view)), (1, tv(&f.surface.view)), (2, tv(&r.colour[r.read].view)),
                (3, tv(&r.meta[r.read].view)), (4, tv(&r.colour[write].view)), (5, tv(&r.meta[write].view)),
                (6, f.params.as_entire_binding()), (7, r.counts.binding()),
                (8, wgpu::BindingResource::Sampler(&r.pipes.sampler)), (9, tv(f.coverage)),
                (10, tv(f.occluder)), (11, f.sensor.as_entire_binding()),
            ])
        });
        let label = if glow { "temporal glow resolve" } else { "temporal resolve" };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: None });
        pass.set_pipeline(if glow { &r.pipes.glow_pipe } else { &r.pipes.pipe });
        pass.set_bind_group(0, bind, &[]);
        pass.dispatch_workgroups(f.size.0.div_ceil(8), f.size.1.div_ceil(8), 1);
        drop(pass);
        r.counts.finish(encoder);
        r.read = write;
    }
}

impl Own {
    fn new(gpu: &Gpu, size: (u32, u32), display: &wgpu::BindGroupLayout, pipes: &Pipelines) -> Self {
        use wgpu::{TextureFormat as F, TextureUsages as U};
        let usage = U::TEXTURE_BINDING | U::STORAGE_BINDING;
        let colour = ["temporal colour even", "temporal colour odd"].map(|label| image(gpu, label, (size.0, size.1, 1),
            wgpu::TextureDimension::D2, F::Rgba16Float, usage));
        let meta = ["temporal facts even", "temporal facts odd"].map(|label| image(gpu, label, (size.0, size.1, 1),
            wgpu::TextureDimension::D2, F::Rg32Uint, usage));
        let output = colour.each_ref().map(|im| group(gpu, "temporal display", display, &[(0, wgpu::BindingResource::TextureView(&im.view))]));
        let counts = super::super::work_count::WorkCounter::new(gpu, "temporal work");
        Self { pipes: pipes.clone(), counts, colour, meta, output, frames: None, read: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::{CoreCamera, camera};

    #[test]
    fn temporal_frame_groups_follow_the_three_scene_views() {
        use wgpu::{TextureDimension::D2, TextureFormat as F, TextureUsages as U};
        let gpu = Gpu::open().expect("GPU for temporal bindings");
        let display = layout(&gpu, "temporal display", &[entry(0, float2d(), wgpu::ShaderStages::FRAGMENT)]);
        let mut resolve = Resolve::new(&gpu, (8, 8), (8, 8), &display, &Pipelines::build(&gpu), None).unwrap();
        let plane = |format| image(&gpu, "scene", (8, 8, 1), D2, format, U::TEXTURE_BINDING);
        let colours = [plane(F::Rgba16Float), plane(F::Rgba16Float)];
        let surfaces = [plane(F::Rg32Uint), plane(F::Rg32Uint)];
        let occluder = plane(F::R32Float);
        // Record without submitting. These inputs carry no pixels. The integration
        // tests separately inspect the resolved pictures and history weights.
        let mut frame = |c: usize, s: usize, plants: bool, count: bool| {
            let before = gpu.creation_counts();
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            resolve.record(&gpu, &mut encoder, &colours[c], &surfaces[s],
                plants.then_some(&occluder.view), None, (SunPath::March, false), count).unwrap();
            let _ = encoder.finish();
            gpu.creation_counts().bind_groups - before.bind_groups
        };
        // GLOW-EDGE: two passes a frame (the colour's and the glow's), each with its own group.
        for (c, s, plants) in [(0, 0, false), (1, 0, false), (1, 1, false), (1, 1, true), (1, 1, false)] {
            assert_eq!(frame(c, s, plants, false), 2);
            assert_eq!(frame(c, s, plants, false), 2);
            assert_eq!(frame(c, s, plants, true), 0);
            assert_eq!(frame(c, s, plants, true), 0);
        }
        let errors = gpu.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn temporal_upscale_rounds_sizes_and_picks_the_nearest_jittered_sample() {
        assert_eq!(scene_size((2560, 1440), 1.5), (1707, 960));
        assert_eq!(scene_size((2560, 1440), 2.), (1280, 720));
        assert_eq!(scene_size((1, 1), 2.), (1, 1));
        // 2x: low sample centres at 1.8, 3.8, ... in x and 0.2, 2.2, ... in y.
        let sample = |p| sample_at(p, (8, 8), (4, 4), [0.4, -0.4]);
        assert_eq!(sample((2, 1)), (0, 1));
        assert_eq!(sample((3, 2)), (1, 1));
        assert_eq!(sample((0, 7)), (0, 3));
    }

    #[test]
    fn one_cycle_of_jitter_stays_inside_the_pixel_and_centres_on_it() {
        // Eight Halton(2,3) points: inside the pixel, four on each side of its centre in x,
        // and their mean within an eighth of a pixel of the centre in both axes.
        let pts: Vec<_> = (0..8).map(jitter).collect();
        assert!(pts.iter().all(|p| p[0].abs() < 0.5 && p[1].abs() < 0.5));
        assert_eq!(pts.iter().filter(|p| p[0] < 0.).count(), 4);
        let mean = |k: usize| pts.iter().map(|p| p[k]).sum::<f32>() / 8.;
        assert!(mean(0).abs() <= 0.125 && mean(1).abs() <= 0.125, "{} {}", mean(0), mean(1));
    }

    #[test]
    fn a_lap_across_the_seam_projects_like_the_camera_never_wrapped() {
        // A camera, and the same camera one ring lap (640 voxels) along x and one torus lap
        // (96) along z: carried to the second's lap, the first projects each point of that
        // lap where it put the matching point of its own.
        let size = (320, 180);
        let a = CoreCamera::perspective([639.5, 20., 95.], 30., 35., 40., 60.).view(size);
        let b = CoreCamera::perspective([639.5 - 640., 20., 95. - 96.], 30., 35., 40., 60.).view(size);
        let carried = carry_laps(a, &b, [640., 96.]);
        for p in [[600.0f32, 10., 80.], [650., 0., 100.], [620., 30., 90.]] {
            let q = [p[0] - 640., p[1], p[2] - 96.];
            let want = camera::transform(&a.view_proj, p, 1.);
            let got = camera::transform(&carried.view_proj, q, 1.);
            for k in 0..4 {
                assert!((want[k] - got[k]).abs() <= 1e-3 * want[3].abs().max(1.), "{p:?}: {want:?} vs {got:?}");
            }
        }
        assert!((carried.eye[0] - b.eye[0]).abs() < 1e-3 && (carried.eye[2] - b.eye[2]).abs() < 1e-3);
        // Not wrapped: nothing moves.
        assert_eq!(carry_laps(a, &a, [640., 96.]).view_proj, a.view_proj);
    }
}
