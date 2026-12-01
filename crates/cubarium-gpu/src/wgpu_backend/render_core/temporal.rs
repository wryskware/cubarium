//! Development free-camera colour resolve. History is linear, before the sRGB conversion.
use super::{CS, CoreView, Gpu, Image, compute, entry, float2d, group, image, layout, sampled, storage, uniform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub period: u32,
    pub history: f32,
    pub clamp: f32,
    pub flat_history: f32,
    pub depth_tolerance: f32,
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

/// Shift the integration point in both representations of the projection. Clip-space
/// translation has the opposite sign from the shift of a ray's sample in pixel space.
fn shift(mut view: CoreView, size: (u32, u32), j: [f32; 2]) -> CoreView {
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

pub(super) struct Resolve {
    pipe: wgpu::ComputePipeline,
    pub(super) counts: super::super::work_count::WorkCounter,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    history: [Image; 2],
    output: [wgpu::BindGroup; 2],
    read: usize,
    phase: u32,
    previous: Option<(CoreView, Settings, u64)>,
    rows: Vec<[f32; 4]>,
}

impl Resolve {
    pub fn new(gpu: &Gpu, size: (u32, u32), display: &wgpu::BindGroupLayout) -> Self {
        use wgpu::{TextureFormat as F, TextureViewDimension::D2, TextureUsages as U};
        let layout = layout(gpu, "temporal", &[
            entry(0, float2d(), CS), entry(1, sampled(wgpu::TextureSampleType::Uint, D2), CS),
            entry(2, float2d(), CS), entry(3, storage(F::Rgba16Float, D2), CS), entry(4, uniform(false), CS),
            super::super::work_count::layout_entry(5, CS),
        ]);
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("temporal resolve"), source: wgpu::ShaderSource::Wgsl(include_str!("temporal.wgsl").into()),
        });
        let pipe = compute(gpu, "temporal resolve", &module, "resolve", &[Some(&layout)], &[]);
        let history = ["temporal even", "temporal odd"].map(|label| image(gpu, label, (size.0, size.1, 1),
            wgpu::TextureDimension::D2, F::Rgba16Float, U::TEXTURE_BINDING | U::STORAGE_BINDING));
        let output = history.each_ref().map(|im| group(gpu, "temporal display", display, &[(0, wgpu::BindingResource::TextureView(&im.view))]));
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("temporal cameras"), size: 15 * 16, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let counts = super::super::work_count::WorkCounter::new(gpu, "temporal work");
        Self { pipe, layout, params, history, output, counts, read: 0, phase: 0, previous: None, rows: Vec::with_capacity(15) }
    }

    pub fn begin(&mut self, view: CoreView, size: (u32, u32), settings: Settings, epoch: u64) -> CoreView {
        let previous = self.previous.filter(|(p, s, e)| {
            let distance: f32 = (0..3).map(|k| (p.eye[k] - view.eye[k]).powi(2)).sum();
            let cosine: f32 = (0..3).map(|k| p.forward[k] * view.forward[k]).sum();
            *s == settings && *e == epoch && p.slice == view.slice && (p.rays.dir_x == [0.; 3]) == (view.rays.dir_x == [0.; 3])
                && distance <= settings.cut_distance.powi(2) && cosine >= settings.cut_angle.to_radians().cos()
        });
        if previous.is_none() { self.phase = 0; }
        let j = if previous.is_none() { [0.; 2] } else {
            let n = self.phase + 1;
            self.phase = n % settings.period.max(1);
            [radical_inverse(n, 2) - 0.5, radical_inverse(n, 3) - 0.5]
        };
        let p = previous.map_or(view, |(p, _, _)| p);
        self.rows.clear();
        self.rows.extend(p.view_proj);
        // History lives on the fixed output grid. Use the centred ray at the sampled
        // surface depth to transport the output pixel centre into the previous camera.
        for v in [view.rays.origin, view.rays.origin_x, view.rays.origin_y, view.rays.dir,
            view.rays.dir_x, view.rays.dir_y, view.forward, p.eye, p.forward] {
            self.rows.push([v[0], v[1], v[2], 0.]);
        }
        self.rows.push([settings.history, settings.clamp, settings.flat_history, settings.depth_tolerance]);
        self.rows.push([f32::from(previous.is_some()), 0., 0., 0.]);
        self.previous = Some((view, settings, epoch));
        shift(view, size, j)
    }

    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &Image, surface: &Image, rain: [f32; 3], counting: bool) -> &wgpu::BindGroup {
        self.counts.set(gpu, counting);
        self.counts.begin(gpu);
        let write = 1 - self.read;
        self.rows.last_mut().unwrap()[1] = rain.iter().copied().fold(0., f32::max);
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&self.rows));
        let tv = wgpu::BindingResource::TextureView;
        let bind = group(gpu, "temporal frame", &self.layout, &[
            (0, tv(&src.view)), (1, tv(&surface.view)), (2, tv(&self.history[self.read].view)),
            (3, tv(&self.history[write].view)), (4, self.params.as_entire_binding()), (5, self.counts.binding()),
        ]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("temporal resolve"), timestamp_writes: None });
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(src.texture.width().div_ceil(8), src.texture.height().div_ceil(8), 1);
        drop(pass);
        self.counts.finish(encoder);
        self.read = write;
        &self.output[write]
    }
}
