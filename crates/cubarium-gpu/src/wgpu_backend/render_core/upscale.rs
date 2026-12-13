//! AA-SETTINGS: the render scale without the temporal resolve ([`super::CoreLook::upscale`]).
//! Under Off and Four samples the scene is drawn at the scaled size (four samples resolved
//! there) and one compute pass reads it bilinearly up to the picture's size, in the slot the
//! temporal resolve fills under Smooth: after the world's colour, water and life, before the
//! atmosphere, particles and bloom, which then draw at the picture's size from the centred
//! camera, as they do after the temporal resolve. At 100 % there is no pass.
use super::{CS, CoreView, Gpu, Image, compute, entry, group, image, layout, sampled, storage};

/// The pass's pipeline, sampler and layout (built with the core's other pipelines, so a change
/// of setting compiles nothing on the frame).
#[derive(Clone)]
pub(super) struct Pipelines {
    pipe: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
}

impl Pipelines {
    pub(super) fn build(gpu: &Gpu) -> Self {
        use wgpu::{TextureFormat as F, TextureViewDimension::D2};
        let layout = layout(gpu, "upscale", &[
            entry(0, sampled(wgpu::TextureSampleType::Float { filterable: true }, D2), CS),
            entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), CS),
            entry(2, storage(F::Rgba16Float, D2), CS),
        ]);
        // Clamped at the picture's edges, linear between scene pixels: plain bilinear.
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("upscale"), mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale"), source: wgpu::ShaderSource::Wgsl(include_str!("upscale.wgsl").into()),
        });
        let pipe = compute(gpu, "upscale", &module, "upscale", &[Some(&layout)], &[]);
        Self { pipe, sampler, layout }
    }
}

/// The picture-sized colour the scene is brought up into, and its display group.
pub(super) struct Upscale {
    /// The picture's size.
    pub(super) size: (u32, u32),
    /// The scene's (drawn) size.
    pub(super) scene: (u32, u32),
    pipes: Pipelines,
    colour: Image,
    display: wgpu::BindGroup,
    /// The scene colour last bound, and its group.
    bound: Option<(wgpu::TextureView, wgpu::BindGroup)>,
}

impl Upscale {
    pub(super) fn new(gpu: &Gpu, size: (u32, u32), scene: (u32, u32), display: &wgpu::BindGroupLayout, pipes: &Pipelines) -> Self {
        use wgpu::{TextureFormat as F, TextureUsages as U};
        let colour = image(gpu, "upscaled colour", (size.0, size.1, 1), wgpu::TextureDimension::D2, F::Rgba16Float,
            U::TEXTURE_BINDING | U::STORAGE_BINDING);
        let display = group(gpu, "upscaled display", display, &[(0, wgpu::BindingResource::TextureView(&colour.view))]);
        Self { size, scene, pipes: pipes.clone(), colour, display, bound: None }
    }

    /// The picture-sized colour (after [`Self::record`]): what the atmosphere reads in place of
    /// the world's colour.
    pub(super) fn resolved(&self) -> &Image {
        &self.colour
    }

    /// The display group of [`Self::resolved`] (a picture without the atmosphere).
    pub(super) fn display(&self) -> &wgpu::BindGroup {
        &self.display
    }

    /// Bring `src` (the world's colour at the scene's size) up to the picture's size.
    pub(super) fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, src: &Image) {
        if self.bound.as_ref().is_none_or(|(v, _)| *v != src.view) {
            let tv = wgpu::BindingResource::TextureView;
            let bind = group(gpu, "upscale", &self.pipes.layout, &[
                (0, tv(&src.view)), (1, wgpu::BindingResource::Sampler(&self.pipes.sampler)), (2, tv(&self.colour.view)),
            ]);
            self.bound = Some((src.view.clone(), bind));
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("upscale"), timestamp_writes: None });
        pass.set_pipeline(&self.pipes.pipe);
        pass.set_bind_group(0, &self.bound.as_ref().unwrap().1, &[]);
        pass.dispatch_workgroups(self.size.0.div_ceil(8), self.size.1.div_ceil(8), 1);
    }
}

/// `view` (the picture's camera at `size`) with its rays stepped for `scene`'s pixels: the
/// same frustum, fewer pixels. No jitter. Its projection is unchanged (clip space has no
/// pixel size).
pub(super) fn scene_view(view: &CoreView, size: (u32, u32), scene: (u32, u32)) -> CoreView {
    let mut low = *view;
    let sx = size.0 as f32 / scene.0 as f32;
    let sy = size.1 as f32 / scene.1 as f32;
    for k in 0..3 {
        low.rays.origin_x[k] *= sx;
        low.rays.dir_x[k] *= sx;
        low.rays.origin_y[k] *= sy;
        low.rays.dir_y[k] *= sy;
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    /// A scene pixel's centre is the picture point its bilinear read is centred on: scene
    /// pixel `i` steps to picture position `(i + 0.5) * size / scene`.
    #[test]
    fn scene_view_keeps_the_frustum() {
        let size = (96, 54);
        let scene = super::super::temporal::scene_size(size, 1.5);
        assert_eq!(scene, (64, 36));
        let view = CoreCamera::orthographic([10.0, 0.0, 20.0], 0.4, 35.0, 32.0).view(size);
        let low = scene_view(&view, size, scene);
        assert_eq!(low.view_proj, view.view_proj);
        let at = |v: &CoreView, x: f32, y: f32| -> [f32; 3] {
            std::array::from_fn(|k| v.rays.origin[k] + x * v.rays.origin_x[k] + y * v.rays.origin_y[k])
        };
        for (i, j) in [(0, 0), (63, 35), (17, 9)] {
            let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
            let full = at(&view, x * 1.5, y * 1.5);
            let drawn = at(&low, x, y);
            for k in 0..3 {
                assert!((full[k] - drawn[k]).abs() < 1e-3, "pixel {i},{j}: {full:?} vs {drawn:?}");
            }
        }
        assert_eq!(scene_view(&view, size, size).rays, view.rays);
    }
}
