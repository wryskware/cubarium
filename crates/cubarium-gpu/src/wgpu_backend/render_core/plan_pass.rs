//! GPU resources for the model view. Normal-only renderers never allocate them.
use super::{CS, Gpu, Image, Targets, compute, entry, float2d, group, image, layout, sampled, storage, uniform};
use super::plan::{PlanLook, PlanTreatment};
use wgpu::{BindingResource as R, TextureFormat as F, TextureUsages as U, TextureViewDimension as V};

pub(crate) const SOURCE: &str = include_str!("../../../shaders/rcore_plan.wgsl");

pub(super) struct PlanPass {
    style: wgpu::Buffer,
    sampler: wgpu::Sampler,
    scene_layout: wgpu::BindGroupLayout,
    down_layout: wgpu::BindGroupLayout,
    finish_layout: wgpu::BindGroupLayout,
    scene: wgpu::ComputePipeline,
    down: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    pub targets: Option<PlanTargets>,
}

pub(super) struct PlanTargets {
    generation: u64,
    pub scene: Image,
    pub shown: Image,
    scene_groups: [wgpu::BindGroup; 2],
    down: wgpu::BindGroup,
    finish: [wgpu::BindGroup; 2],
    // Sky targets are built on demand. Keep their resolve input only while bound.
    finish_sky: Option<wgpu::BindGroup>,
    halo: Image,
    pub resolve: wgpu::BindGroup,
}

impl PlanPass {
    pub fn new(gpu: &Gpu) -> Self {
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("colony plan view"), source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
        });
        let sampler_entry = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let filtered = sampled(wgpu::TextureSampleType::Float { filterable: true }, V::D2);
        let rgba = storage(F::Rgba16Float, V::D2);
        let scene_layout = layout(gpu, "plan surface inputs", &[
            entry(0, uniform(false), CS), entry(1, uniform(false), CS),
            entry(2, sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(3, float2d(), CS), entry(4, float2d(), CS), entry(5, rgba, CS),
        ]);
        let down_layout = layout(gpu, "plan bloom inputs", &[
            entry(6, filtered, CS), entry(7, rgba, CS), entry(9, sampler_entry, CS),
        ]);
        let finish_layout = layout(gpu, "plan composition inputs", &[
            entry(0, uniform(false), CS), entry(6, float2d(), CS), entry(8, filtered, CS),
            entry(9, sampler_entry, CS), entry(10, float2d(), CS), entry(11, rgba, CS),
        ]);
        let scene = compute(gpu, "plan surfaces", &shader, "scene", &[Some(&scene_layout)], &[]);
        let down = compute(gpu, "plan emission", &shader, "downsample", &[Some(&down_layout)], &[]);
        let finish = compute(gpu, "plan bloom and scanlines", &shader, "finish", &[Some(&finish_layout)], &[]);
        let style = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("plan treatment"), size: 7 * 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("plan emission filter"), mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        Self { style, sampler, scene_layout, down_layout, finish_layout, scene, down, finish, targets: None }
    }

    fn finish_group(&self, gpu: &Gpu, scene: &Image, halo: &Image, normal: &Image, shown: &Image) -> wgpu::BindGroup {
        group(gpu, "plan composition", &self.finish_layout, &[
            (0, self.style.as_entire_binding()), (6, R::TextureView(&scene.view)),
            (8, R::TextureView(&halo.view)), (9, R::Sampler(&self.sampler)),
            (10, R::TextureView(&normal.view)), (11, R::TextureView(&shown.view)),
        ])
    }

    pub fn prepare(&mut self, gpu: &Gpu, t: &Targets, camera: &wgpu::Buffer,
        resolve_layout: &wgpu::BindGroupLayout, sky: Option<&Image>, look: PlanLook,
    ) {
        if self.targets.as_ref().is_none_or(|p| p.generation != t.generation) {
            let make = |name, w, h, usage| image(gpu, name, (w,h,1), wgpu::TextureDimension::D2, F::Rgba16Float, usage);
            let rw = U::TEXTURE_BINDING | U::STORAGE_BINDING;
            let (w, h) = t.size;
            let scene = make("plan surface colours", w, h, rw | U::RENDER_ATTACHMENT);
            let halo = make("plan emission quarter size", w.div_ceil(4), h.div_ceil(4), rw);
            let shown = make("plan shown colour", w, h, rw);
            let scene_groups = [false, true].map(|water| group(gpu, "plan surface inputs", &self.scene_layout, &[
                (0, self.style.as_entire_binding()), (1, camera.as_entire_binding()),
                (2, R::TextureView(&t.surface.view)), (3, R::TextureView(&t.water.view)),
                (4, R::TextureView(&t.final_colour(water).view)), (5, R::TextureView(&scene.view)),
            ]));
            let down = group(gpu, "plan bloom inputs", &self.down_layout, &[
                (6, R::TextureView(&scene.view)), (7, R::TextureView(&halo.view)), (9, R::Sampler(&self.sampler)),
            ]);
            let finish = [false, true].map(|water| self.finish_group(gpu, &scene, &halo, t.final_colour(water), &shown));
            let resolve = group(gpu, "resolve plan picture", resolve_layout, &[(0, R::TextureView(&shown.view))]);
            self.targets = Some(PlanTargets { generation: t.generation, scene, halo, shown,
                scene_groups, down, finish, finish_sky: None, resolve });
        }
        if let (Some(sky), Some(t)) = (sky, self.targets.as_ref()) {
            if t.finish_sky.is_none() {
                let bind = self.finish_group(gpu, &t.scene, &t.halo, sky, &t.shown);
                self.targets.as_mut().unwrap().finish_sky = Some(bind);
            }
        }
        gpu.queue.write_buffer(&self.style, 0, bytemuck::cast_slice(&style_block(look)));
    }

    pub fn record_scene(&self, encoder: &mut wgpu::CommandEncoder, water: bool, size: (u32, u32)) {
        let t = self.targets.as_ref().unwrap();
        dispatch(encoder, "plan surfaces", &self.scene, &t.scene_groups[usize::from(water)], size);
    }

    pub fn record_post(&self, encoder: &mut wgpu::CommandEncoder, water: bool, sky: bool, size: (u32, u32)) {
        let t = self.targets.as_ref().unwrap();
        dispatch(encoder, "plan emission", &self.down, &t.down, (size.0.div_ceil(4), size.1.div_ceil(4)));
        let bind = if sky { t.finish_sky.as_ref().unwrap() } else { &t.finish[usize::from(water)] };
        dispatch(encoder, "plan bloom and scanlines", &self.finish, bind, size);
    }
}

/// The shader's `Plan` block for `look` (SENSOR: the sensor view writes its own with it).
pub(super) fn style_block(look: PlanLook) -> [[f32; 4]; 7] {
    let style = look.style;
    let treatment = match look.treatment {
        PlanTreatment::Minimal => 0.0, PlanTreatment::Volumetric => 1.0, PlanTreatment::Solid => 2.0,
    };
    let rgb = |[r,g,b]: [f32; 3]| [r,g,b,0.0];
    let shading = if look.treatment == PlanTreatment::Solid { style.volumetric_shading.clamp(0.0, 1.0) } else { 0.0 };
    [
        [style.line_width, style.glow_strength, style.bloom_strength, style.scanline_strength],
        [style.fill_opacity, treatment, look.amount.clamp(0.0, 1.0), style.contour_interval],
        rgb(style.terrain_blue), rgb(style.terrain_violet), rgb(style.water_colour), rgb(style.background),
        [shading, style.volumetric_fill, style.volumetric_bloom, 0.0],
    ]
}

fn dispatch(encoder: &mut wgpu::CommandEncoder, label: &str, pipe: &wgpu::ComputePipeline,
    group: &wgpu::BindGroup, size: (u32, u32),
) {
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: None });
    pass.set_pipeline(pipe);
    pass.set_bind_group(0, group, &[]);
    pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
}
