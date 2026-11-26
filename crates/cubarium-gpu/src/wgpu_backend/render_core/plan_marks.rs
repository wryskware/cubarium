//! The colony's plan cells are a separate instance stream. Replacing them never
//! invalidates a mesh, changes a pick, or touches the resident world volume.
use std::sync::Arc;

use super::{CoreView, Gpu, RenderCore, entry, group, layout, sampled, uniform};
use crate::wgpu_backend::mesh_core::laps_2d;

/// Packed vertex input: canonical voxel coordinates and semantic emission.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PlanMarkCell {
    pub cell: [u32; 3],
    pub state: u32,
}

impl PlanMarkCell {
    pub const PENDING: u32 = 0;
    pub const BLOCKED: u32 = 1;
    pub const HIGHLIGHTED: u32 = 2;
}

#[derive(Default)]
pub(super) struct PlanMarkLayer {
    cells: Arc<[PlanMarkCell]>,
    gpu: Option<MarkGpu>,
    dirty: bool,
}

impl RenderCore {
    pub fn set_plan_marks(&mut self, cells: Arc<[PlanMarkCell]>) {
        if !Arc::ptr_eq(&self.plan_marks.cells, &cells) {
            self.plan_marks.cells = cells;
            self.plan_marks.dirty = true;
        }
    }
}

// Keep the shell of adjoining cells. Interior coplanar faces would compound the
// emission dozens of times through a wall, hiding both its outline and any selection.
fn shell_instances(cells: &[PlanMarkCell], dims: [u32; 3], wrap_z: bool) -> Vec<[u32; 4]> {
    let states: std::collections::HashMap<_, _> = cells.iter().map(|m| (m.cell, m.state)).collect();
    cells.iter().map(|m| {
        let mut hidden = 0;
        for face in 0..6 {
            let axis = face / 2;
            let mut other = m.cell;
            let mut n = i64::from(other[axis]) + if face % 2 == 0 { -1 } else { 1 };
            if axis == 0 || (axis == 2 && wrap_z) { n = n.rem_euclid(i64::from(dims[axis].max(1))); }
            let Ok(value) = u32::try_from(n) else { continue };
            other[axis] = value;
            if states.get(&other) == Some(&m.state) { hidden |= 1 << face; }
        }
        [m.cell[0], m.cell[1], m.cell[2], m.state | (hidden << 8)]
    }).collect()
}

struct MarkGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    camera: wgpu::Buffer,
    instances: wgpu::Buffer,
}

fn buffer(gpu: &Gpu, label: &str, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label), size: bytes, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
    })
}

impl MarkGpu {
    fn new(gpu: &Gpu, bytes: u64) -> Self {
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plan mark boxes"), source: wgpu::ShaderSource::Wgsl(include_str!("../../../shaders/rcore_plan_marks.wgsl").into()),
        });
        let layout = layout(gpu, "plan mark inputs", &[
            entry(0, uniform(false), wgpu::ShaderStages::VERTEX_FRAGMENT),
            entry(1, sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), wgpu::ShaderStages::FRAGMENT),
        ]);
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plan marks"), bind_group_layouts: &[Some(&layout)], immediate_size: 8,
        });
        let pipeline = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("plan marks"), layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader, entry_point: Some("vertex"), compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 16, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Uint32x4],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader, entry_point: Some("fragment"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            multiview_mask: None, cache: gpu.disk_pipeline_cache(),
        });
        let camera = buffer(gpu, "plan mark camera", 7 * 16, wgpu::BufferUsages::UNIFORM);
        let instances = buffer(gpu, "plan mark cells", bytes, wgpu::BufferUsages::VERTEX);
        Self { pipeline, layout, camera, instances }
    }
}

impl PlanMarkLayer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, view: &CoreView,
        (w, h, d): (u32, u32, u32), wrap_z: bool, surface: &wgpu::TextureView, target: &wgpu::TextureView,
        fill_opacity: f32, line_width: f32, glow: f32,
    ) {
        if self.cells.is_empty() { return; }
        let bytes = std::mem::size_of_val(&*self.cells) as u64;
        let data = self.gpu.get_or_insert_with(|| MarkGpu::new(gpu, bytes));
        if data.instances.size() < bytes {
            data.instances = buffer(gpu, "plan mark cells", bytes, wgpu::BufferUsages::VERTEX);
        }
        if self.dirty {
            let shell = shell_instances(&self.cells, [w,h,d], wrap_z);
            gpu.queue.write_buffer(&data.instances, 0, bytemuck::cast_slice(&shell));
            self.dirty = false;
        }
        let [a, b, c, e] = view.view_proj;
        let [ex, ey, ez] = view.eye;
        let [fx, fy, fz] = view.forward;
        let frame = [a, b, c, e, [ex, ey, ez, 0.], [fx, fy, fz, view.visible_top(h) as f32], [fill_opacity, line_width, glow, 0.]];
        gpu.queue.write_buffer(&data.camera, 0, bytemuck::cast_slice(&frame));
        let inputs = group(gpu, "plan marks", &data.layout, &[
            (0, data.camera.as_entire_binding()), (1, wgpu::BindingResource::TextureView(surface)),
        ]);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("plan mark boxes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })], ..Default::default()
        });
        pass.set_pipeline(&data.pipeline);
        pass.set_bind_group(0, &inputs, &[]);
        pass.set_vertex_buffer(0, data.instances.slice(..bytes));
        let dims = [w as f32, h as f32, d as f32];
        for (x, z) in laps_2d(view, dims, wrap_z, 0.).in_view(view, dims, 0.) {
            pass.set_immediates(0, bytemuck::cast_slice(&[x as f32 * dims[0], z as f32 * dims[2]]));
            pass.draw(0..36, 0..self.cells.len() as u32);
        }
    }
}
