//! Counters for the plant list and the depth test. Resources exist only for counted frames.
//! One is blended into each sample on a successful depth write. Half floats count exactly
//! up to 2048. Report every sample at the limit so a saturated count is identifiable.

use super::{Gpu, PlantPipelines, compute_pipeline, group, layout, plain, render_pipeline, texture_entry};
use crate::wgpu_backend::work_count::WorkCounter;

pub(super) struct VisibilityCount {
    pub(super) vis: wgpu::RenderPipeline,
    pub(super) depth_layout: wgpu::BindGroupLayout,
    pub(super) stats: Option<super::plant_stats::VisStats>,
    pub(super) census: wgpu::ComputePipeline,
    pub(super) args_layout: wgpu::BindGroupLayout,
    /// FAR-COVER-2: the far blocks' counting build (FEED_LIFE only).
    pub(super) far_vis: Option<wgpu::RenderPipeline>,
    reduce: wgpu::ComputePipeline,
    reduce_layout: wgpu::BindGroupLayout,
}

impl VisibilityCount {
    pub(super) fn new(gpu: &Gpu, pl: &PlantPipelines) -> Self {
        let constants: Vec<_> = pl.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let [w, d, c] = &pl.vis_layouts;
        let float = wgpu::TextureSampleType::Float { filterable: false };
        let depth_layout = layout(gpu, "counted plant terrain depth", &[texture_entry(17, float, false)]);
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let writes = wgpu::ColorTargetState {
            format: wgpu::TextureFormat::R16Float,
            blend: Some(wgpu::BlendState { color: add, alpha: add }),
            write_mask: wgpu::ColorWrites::RED,
        };
        let vis = render_pipeline(gpu, "core plant visibility (counting)",
            &[Some(w), Some(d), Some(c), Some(&depth_layout)], 64,
            (&pl.module, "rcPlantVert", &constants), (&pl.module, "rcPlantVisCount", &constants),
            &[plain(wgpu::TextureFormat::Rg32Uint), Some(writes)], true, 1);

        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plant depth write sum"),
            source: wgpu::ShaderSource::Wgsl(include_str!("plant_vis_count.wgsl").into()),
        });
        let reduce_layout = layout(gpu, "plant depth write sum", &[texture_entry(0, float, false),
            crate::wgpu_backend::work_count::layout_entry(1, wgpu::ShaderStages::COMPUTE)]);
        let reduce = compute_pipeline(gpu, "plant depth write sum", &[Some(&reduce_layout)], &module, "totalWrites", &[]);
        let mut args_entry = super::storage_entry(57);
        args_entry.visibility = wgpu::ShaderStages::COMPUTE;
        let args_layout = layout(gpu, "counted plant draw arguments", &[args_entry]);
        let census = compute_pipeline(gpu, "plant cell census",
            &[Some(w), Some(&pl.compute_layout), Some(c), Some(&args_layout)], &pl.module, "countPlantCells", &constants);
        let far_vis = pl.feed_life.then(|| super::plant_far_pipeline(gpu, pl, "rcPlantFarVisCount", Some(&depth_layout)));
        Self { vis, depth_layout, reduce, reduce_layout, stats: super::plant_stats::VisStats::new(gpu), args_layout, census, far_vis }
    }

    pub(super) fn sum(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder,
                      writes: &wgpu::TextureView, counts: &WorkCounter, size: (u32, u32)) {
        let inputs = group(gpu, "plant depth write sum", &self.reduce_layout, &[
            (0, wgpu::BindingResource::TextureView(writes)), (1, counts.binding()),
        ]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("sum plant depth writes"), timestamp_writes: None,
        });
        pass.set_pipeline(&self.reduce);
        pass.set_bind_group(0, &inputs, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(16), size.1.div_ceil(16), 1);
    }
}
