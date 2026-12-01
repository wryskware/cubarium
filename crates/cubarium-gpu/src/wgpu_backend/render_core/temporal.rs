//! Development free-camera temporal resolve (TAA-PROTO, TAA-2): one sample a pixel, its
//! position moved by a Halton(2,3) cycle, and one compute pass over buffers the frame already
//! made. The scene is drawn once, jittered: the surface (and so a pick) is the jittered
//! frame's, within half a pixel of the pointer. The resolve runs on the world's colour after
//! the water and life passes and before the atmosphere, so the sky, the weather (rain
//! streaks), the particles and the bloom are drawn after it from the centred camera and never
//! enter history. History is linear colour plus a word of facts about it (`temporal.wgsl`).
//!
//! What history trusts, from what the renderer knows exactly (not colour disagreement):
//! - **the camera**: bit-for-bit unchanged, a pixel's history is its own (no reprojection);
//!   moved, the centred cameras reproject it by depth, the previous one carried by whole laps
//!   across the world's wrap seam. A cut (an explicit one, a jump or turn past the knobs, a
//!   resize, a load, a rebind, a changed setting) starts history cold.
//! - **depth**: each history texel keeps the nearest and farthest depth its samples saw (its
//!   jitter envelope); a tap is used where that envelope meets the depths of the current 3x3
//!   neighbourhood, so an edge the jitter crosses keeps its history and a disocclusion drops
//!   it. A tap magnified past `zoom_limit` (a zoom cut) is dropped too.
//! - **stillness**: on an unchanged camera a pixel averages one whole jitter cycle exactly,
//!   then holds (each new sample weighs `1 / still_frames`).
//! - **the life clock**: while the frame clock holds, animals, plants and water are as still as
//!   the terrain. While it runs, an animal pixel takes its sample alone and is never history
//!   (so nothing trails behind it), and plant and water pixels keep a short history
//!   (`live_frames`), the water's clamped to its 3x3 neighbourhood.
//! - **a change on a still camera** (a moving sun shadow, wetting, an edit at the same depth):
//!   a sample outside the pixel's own jitter-cycle luma envelope by `change` restarts it.
use super::{CS, CoreView, Gpu, Image, compute, entry, float2d, group, image, layout, sampled, storage, uniform};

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
    /// On a still camera, how far (square-root luma, 0..1) a sample may leave its pixel's
    /// jitter envelope before the pixel restarts.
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
    /// The ring's width and the torus's depth (0 on a ring), voxels.
    pub laps: [f32; 2],
    /// The life clock (animals, plant sway, water) moved since the last frame.
    pub life_moves: bool,
}

pub(super) struct Resolve {
    /// The picture size its history is.
    pub(super) size: (u32, u32),
    pipe: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    pub(super) counts: super::super::work_count::WorkCounter,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    colour: [Image; 2],
    meta: [Image; 2],
    output: [wgpu::BindGroup; 2],
    read: usize,
    phase: u32,
    /// Frames the camera has been unchanged, saturating.
    still: u32,
    previous: Option<(CoreView, Settings, u64)>,
    rows: [[f32; 4]; PARAM_ROWS],
}

/// `temporal.wgsl`'s `Params`, in rows of four floats.
const PARAM_ROWS: usize = 15;

impl Resolve {
    pub fn new(gpu: &Gpu, size: (u32, u32), display: &wgpu::BindGroupLayout) -> Self {
        use wgpu::{TextureFormat as F, TextureViewDimension::D2, TextureUsages as U};
        let layout = layout(gpu, "temporal", &[
            entry(0, float2d(), CS), entry(1, sampled(wgpu::TextureSampleType::Uint, D2), CS),
            entry(2, sampled(wgpu::TextureSampleType::Float { filterable: true }, D2), CS),
            entry(3, sampled(wgpu::TextureSampleType::Uint, D2), CS),
            entry(4, storage(F::Rgba16Float, D2), CS), entry(5, storage(F::Rg32Uint, D2), CS),
            entry(6, uniform(false), CS), super::super::work_count::layout_entry(7, CS),
            entry(8, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), CS),
        ]);
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("temporal history"), mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("temporal resolve"), source: wgpu::ShaderSource::Wgsl(include_str!("temporal.wgsl").into()),
        });
        let pipe = compute(gpu, "temporal resolve", &module, "resolve", &[Some(&layout)], &[]);
        let usage = U::TEXTURE_BINDING | U::STORAGE_BINDING;
        let colour = ["temporal colour even", "temporal colour odd"].map(|label| image(gpu, label, (size.0, size.1, 1),
            wgpu::TextureDimension::D2, F::Rgba16Float, usage));
        let meta = ["temporal facts even", "temporal facts odd"].map(|label| image(gpu, label, (size.0, size.1, 1),
            wgpu::TextureDimension::D2, F::Rg32Uint, usage));
        let output = colour.each_ref().map(|im| group(gpu, "temporal display", display, &[(0, wgpu::BindingResource::TextureView(&im.view))]));
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("temporal cameras"), size: PARAM_ROWS as u64 * 16, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let counts = super::super::work_count::WorkCounter::new(gpu, "temporal work");
        Self { size, pipe, sampler, layout, params, colour, meta, output, counts, read: 0, phase: 0, still: 0, previous: None,
            rows: [[0.; 4]; PARAM_ROWS] }
    }

    /// The frame's jittered view; its parameters are kept for [`Self::record`].
    pub fn begin(&mut self, view: CoreView, f: FrameFacts) -> CoreView {
        let s = f.settings;
        let previous = self.previous.map(|(p, ps, pe)| (carry_laps(p, &view, f.laps), ps, pe)).filter(|(p, ps, pe)| {
            let distance: f32 = (0..3).map(|k| (p.eye[k] - view.eye[k]).powi(2)).sum();
            let cosine: f32 = (0..3).map(|k| p.forward[k] * view.forward[k]).sum();
            *ps == s && *pe == f.epoch && p.slice == view.slice && (p.rays.dir_x == [0.; 3]) == (view.rays.dir_x == [0.; 3])
                && distance <= s.cut_distance.powi(2) && cosine >= s.cut_angle.to_radians().cos()
        });
        let still = previous.is_some_and(|(p, _, _)| p.rays == view.rays && p.view_proj == view.view_proj);
        self.still = if still { self.still.saturating_add(1) } else { 0 };
        let period = s.period.max(1);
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
            row(r.origin, s.change), row(r.origin_x, s.zoom_limit), row(r.origin_y, s.history_filter), row(r.dir, 0.),
            row(r.dir_x, 0.), row(r.dir_y, 0.),
            row(view.forward, px_prev / px_now.max(1e-12)), row(p.eye, f32::from(persp)), row(p.forward, self.still.min(1 << 20) as f32),
            [rcp(s.still_frames), rcp(s.move_frames), rcp(s.live_frames), s.depth_tolerance],
            [f32::from(still), f32::from(f.life_moves), f32::from(previous.is_some()), period as f32],
        ];
        self.previous = Some((view, s, f.epoch));
        shift(view, f.size, j)
    }

    /// The colour this frame resolved (after [`Self::record`]), linear with the core's sky share
    /// in alpha: what the atmosphere reads in place of the world's colour.
    pub fn resolved(&self) -> &Image {
        &self.colour[self.read]
    }

    /// The display group of [`Self::resolved`] (a picture without the atmosphere).
    pub fn display(&self) -> &wgpu::BindGroup {
        &self.output[self.read]
    }

    /// Resolve `src` (the world's jittered colour) with `surface` into the other history.
    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &Image, surface: &Image, counting: bool) {
        self.counts.set(gpu, counting);
        self.counts.begin(gpu);
        let write = 1 - self.read;
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&self.rows));
        let tv = wgpu::BindingResource::TextureView;
        let bind = group(gpu, "temporal frame", &self.layout, &[
            (0, tv(&src.view)), (1, tv(&surface.view)), (2, tv(&self.colour[self.read].view)),
            (3, tv(&self.meta[self.read].view)), (4, tv(&self.colour[write].view)), (5, tv(&self.meta[write].view)),
            (6, self.params.as_entire_binding()), (7, self.counts.binding()),
            (8, wgpu::BindingResource::Sampler(&self.sampler)),
        ]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("temporal resolve"), timestamp_writes: None });
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(src.texture.width().div_ceil(8), src.texture.height().div_ceil(8), 1);
        drop(pass);
        self.counts.finish(encoder);
        self.read = write;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::{CoreCamera, camera};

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
