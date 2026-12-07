//! **CLOUD-VOXELS**: the stored cloud cells ([`super::cloud_cells`]) on the GPU and drawn. Each
//! frame with clouds as volumes, before the atmosphere pass: the cells brought up to the weather
//! (filled again only when it changed, the faces uploaded only when the cells changed), then two
//! instanced draws of their faces (`shaders/rcore_cloud_cells.wgsl`, a lap of the map an
//! instance): the nearest face's depth at each pixel (CLOUD-VOXELS-LOOK), then the faces, each
//! weighed by how far behind that one it lies, into two images the atmosphere lays over the
//! picture; and the columns' buffer the atmosphere's shadows read.
#![forbid(unsafe_code)]

use super::super::Gpu;
use super::camera::CoreView;
use super::cloud_cells::{CloudCells, Fill, Synced};
use super::clouds::{CloudLook, CloudView, Clouds};
use super::{entry, float2d, group, image, layout, sampled, uniform, Image};

/// `rcore_cloud_cells.wgsl`'s `CloudCam`, bytes.
const CAM_BYTES: u64 = 64 + 6 * 16;
/// A face, bytes (`Quad::packed`).
const QUAD_BYTES: u64 = 16;

/// The pass's WGSL, composed after the core's (`super::source`).
pub fn source() -> anyhow::Result<String> {
    Ok(format!("{}\n{}", super::source()?, include_str!("../../../shaders/rcore_cloud_cells.wgsl")))
}

/// The cells' pipeline and layouts, compiled with the core's ([`super::CorePipelines`]).
#[derive(Clone)]
pub(super) struct CloudPipelines {
    pipeline: wgpu::RenderPipeline,
    /// CLOUD-VOXELS-LOOK: the first draw (the nearest face's depth) and its layout (the second's
    /// without the front image it writes).
    front: wgpu::RenderPipeline,
    front_layout: wgpu::BindGroupLayout,
    cam_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl CloudPipelines {
    pub(super) fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, constants: &[(&str, f64)]) -> anyhow::Result<Self> {
        use wgpu::ShaderStages as St;
        let vf = St::VERTEX_FRAGMENT;
        let source = source()?;
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core cloud cells"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let cam_layout = layout(gpu, "core cloud camera", &[entry(0, uniform(false), vf)]);
        let shared = [
            entry(9, float2d(), St::FRAGMENT),
            entry(11, sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), St::FRAGMENT),
            entry(15, uniform(false), St::FRAGMENT),
            entry(50, uniform(false), vf),
            entry(51, wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            }, St::VERTEX),
        ];
        let front_layout = layout(gpu, "core cloud front", &shared);
        let mut all = shared.to_vec();
        all.push(entry(52, float2d(), St::FRAGMENT));
        let layout = layout(gpu, "core cloud cells", &all);
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("core cloud cells"),
            bind_group_layouts: &[Some(world_layout), Some(&cam_layout), Some(&layout)],
            immediate_size: 0,
        });
        let front_pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("core cloud front"),
            bind_group_layouts: &[Some(world_layout), Some(&cam_layout), Some(&front_layout)],
            immediate_size: 0,
        });
        // The nearest face's depth: a min blend over every face that shows.
        let least = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Min };
        let front = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("core cloud front"),
            layout: Some(&front_pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("ccVert"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("ccFrontFrag"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R16Float,
                    blend: Some(wgpu::BlendState { color: least, alpha: least }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        });
        let add = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add };
        let keep = wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::OneMinusSrc, operation: wgpu::BlendOperation::Add };
        let pipeline = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("core cloud cells"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("ccVert"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("ccFrag"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba16Float,
                        blend: Some(wgpu::BlendState { color: add, alpha: add }),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::R16Float,
                        blend: Some(wgpu::BlendState { color: keep, alpha: keep }),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            // Both sides of every face: a cloud is seen from inside and out.
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        });
        Ok(Self { pipeline, front, front_layout, cam_layout, layout })
    }
}

/// What the cells' pass did last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CloudStats {
    /// Faces stored, laps drawn (instances), and bytes uploaded this frame.
    pub faces: u32,
    pub laps: u32,
    pub upload_bytes: u64,
    /// Grids filled and faces made since the start ([`CloudCells`]).
    pub fills: u64,
    pub walks: u64,
    pub meshes: u64,
    /// The CPU's time on the cells this frame (filling, meshing, uploading), ms.
    pub cells_ms: f64,
}

/// The images the atmosphere pass reads from this pass, and the columns' buffer.
pub(super) struct CloudInputs<'a> {
    pub columns: &'a wgpu::Buffer,
    pub accum: &'a wgpu::TextureView,
    pub reveal: &'a wgpu::TextureView,
}

pub(super) struct CloudLayer {
    pipes: CloudPipelines,
    cam_buffer: wgpu::Buffer,
    cam_group: wgpu::BindGroup,
    cells: CloudCells,
    quads: Option<(wgpu::Buffer, u64)>,
    faces: u32,
    columns: Option<(wgpu::Buffer, u64)>,
    /// The images at their size: the accumulated colour, what is let through, the nearest face.
    targets: Option<((u32, u32), Image, Image, Image)>,
    bytes: Vec<u8>,
    pub(super) stats: CloudStats,
}

impl CloudLayer {
    pub(super) fn new(gpu: &Gpu, pipes: &CloudPipelines, core_cam: &wgpu::Buffer) -> Self {
        let cam_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core cloud cells camera"),
            size: CAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cam_group = group(gpu, "core cloud camera", &pipes.cam_layout, &[(0, core_cam.as_entire_binding())]);
        Self {
            pipes: pipes.clone(),
            cam_buffer,
            cam_group,
            cells: CloudCells::default(),
            quads: None,
            faces: 0,
            columns: None,
            targets: None,
            bytes: Vec::new(),
            stats: CloudStats::default(),
        }
    }

    /// FREE-CAM-OOM: forget the images (made again on the next draw).
    pub(super) fn release_targets(&mut self) {
        self.targets = None;
    }

    /// The cells for now (tests, captures).
    pub fn cells(&self) -> &CloudCells {
        &self.cells
    }

    /// Bring the cells up to `clouds` under the weather (`cover`, `storm`) over map `map`, and
    /// upload what changed. `None` look (the painted sky): everything dropped.
    fn sync(&mut self, gpu: &Gpu, clouds: &Clouds, map: [u32; 3], wrap_z: bool, cover: f32, storm: f32, sun: Option<[f32; 3]>) -> u64 {
        let fill = (clouds.look != CloudLook::Sky).then(|| Fill {
            look: clouds.look,
            map,
            wrap_z,
            base: clouds.base,
            thickness: clouds.thickness,
            size: clouds.size,
            cell: clouds.cell,
            cover,
            storm,
        });
        let mut up = 0;
        match self.cells.sync(fill.as_ref(), sun) {
            Synced::Same => {}
            Synced::None => {
                self.quads = None;
                self.columns = None;
                self.targets = None;
                self.faces = 0;
            }
            synced @ (Synced::Columns | Synced::Faces) => {
                let grid = self.cells.grid().expect("a filled grid");
                let columns: &[u8] = bytemuck::cast_slice(grid.columns());
                let need = (columns.len() as u64).max(16);
                if self.columns.as_ref().is_none_or(|(_, cap)| *cap < need) {
                    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                        label: Some("core cloud columns"),
                        size: need,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.columns = Some((buffer, need));
                }
                gpu.queue.write_buffer(&self.columns.as_ref().unwrap().0, 0, columns);
                up += columns.len() as u64;
                if synced == Synced::Faces {
                    self.bytes.clear();
                    for q in self.cells.quads() {
                        self.bytes.extend_from_slice(bytemuck::cast_slice(&q.packed()));
                    }
                    let need = (self.bytes.len() as u64).max(QUAD_BYTES);
                    if self.quads.as_ref().is_none_or(|(_, cap)| *cap < need) {
                        let cap = need.next_power_of_two();
                        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                            label: Some("core cloud faces"),
                            size: cap,
                            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        self.quads = Some((buffer, cap));
                    }
                    if !self.bytes.is_empty() {
                        gpu.queue.write_buffer(&self.quads.as_ref().unwrap().0, 0, &self.bytes);
                    }
                    up += self.bytes.len() as u64;
                    self.faces = self.cells.quads().len() as u32;
                }
            }
        }
        up
    }

    /// Draw the cells' faces through `view` at `size` into this pass's images (cleared first),
    /// for the atmosphere pass that follows; `colour` and `surface` are the atmosphere's own
    /// inputs, `sky` its block (written this frame). Returns the atmosphere's cloud inputs, or
    /// `None` when clouds are not drawn as volumes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        world: &wgpu::BindGroup,
        view: &CoreView,
        size: (u32, u32),
        jitter: [f32; 2],
        clouds: &Clouds,
        weather: [f32; 3],
        sun: [f32; 3],
        map: [u32; 3],
        wrap_z: bool,
        colour: &wgpu::TextureView,
        surface: &wgpu::TextureView,
        sky: &wgpu::Buffer,
    ) -> Option<CloudInputs<'_>> {
        let [cover, drift, storm] = weather;
        let t0 = std::time::Instant::now();
        // The sun is followed while it is up (its depths otherwise kept: at night).
        let lit = sun.iter().any(|&x| x != 0.0);
        let upload_bytes = self.sync(gpu, clouds, map, wrap_z, cover, storm, lit.then_some(sun));
        self.stats = CloudStats {
            faces: self.faces,
            laps: 0,
            upload_bytes,
            fills: self.cells.fills,
            walks: self.cells.walks,
            meshes: self.cells.meshes,
            cells_ms: t0.elapsed().as_secs_f64() * 1e3,
        };
        let frame = self.cells.grid()?.frame;
        if self.targets.as_ref().is_none_or(|(s, ..)| *s != size) {
            use wgpu::TextureUsages as U;
            let usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
            let d2 = wgpu::TextureDimension::D2;
            let accum = image(gpu, "core cloud accum", (size.0, size.1, 1), d2, wgpu::TextureFormat::Rgba16Float, usage);
            let reveal = image(gpu, "core cloud reveal", (size.0, size.1, 1), d2, wgpu::TextureFormat::R16Float, usage);
            let front = image(gpu, "core cloud front", (size.0, size.1, 1), d2, wgpu::TextureFormat::R16Float, usage);
            self.targets = Some((size, accum, reveal, front));
        }
        // The laps round the eye the reach can see (a lap past it each side for the faces
        // that straddle it).
        let eye = view_eye(view, size);
        let (w, d) = (map[0].max(1) as f32, map[2].max(1) as f32);
        let reach = clouds.reach.max(0.0) * w.max(d);
        let laps_x = (reach / w).ceil() + 1.0;
        let laps_z = if wrap_z { (reach / d).ceil() + 1.0 } else { 0.0 };
        let instances = ((2.0 * laps_x + 1.0) * (2.0 * laps_z + 1.0)) as u32;
        let perspective = view.rays.dir_x.iter().any(|&x| x != 0.0);
        let mut block = [0f32; (CAM_BYTES / 4) as usize];
        for c in 0..4 {
            for r in 0..4 {
                block[c * 4 + r] = view.view_proj[c][r];
            }
        }
        block[16..40].copy_from_slice(&[
            size.0 as f32, size.1 as f32, f32::from(perspective), clouds.opacity.clamp(0.0, 1.0),
            frame.cs[0], frame.cs[1], frame.cs[2], frame.floor,
            w, d, drift, reach,
            laps_x, laps_z, eye[0], eye[2],
            jitter[0], jitter[1], frame.top() - frame.floor, clouds.glow.clamp(0.0, 1.0),
            if lit { self.cells.blend(sun) } else { 1.0 }, clouds.glow_reach.max(0.0), 0.0, 0.0,
        ]);
        gpu.queue.write_buffer(&self.cam_buffer, 0, bytemuck::cast_slice(&block));
        let (_, accum, reveal, front) = self.targets.as_ref().unwrap();
        let draw = clouds.view != CloudView::Off && self.faces > 0;
        let quads = &self.quads.as_ref().map(|q| &q.0);
        let shared = || -> Vec<(u32, wgpu::BindingResource<'_>)> {
            vec![
                (9, wgpu::BindingResource::TextureView(colour)),
                (11, wgpu::BindingResource::TextureView(surface)),
                (15, sky.as_entire_binding()),
                (50, self.cam_buffer.as_entire_binding()),
                (51, quads.expect("faces to draw").as_entire_binding()),
            ]
        };
        // CLOUD-VOXELS-LOOK: the nearest face's depth at each pixel first.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core cloud front"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &front.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 65504.0, g: 0.0, b: 0.0, a: 0.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if draw {
                let g = group(gpu, "core cloud front", &self.pipes.front_layout, &shared());
                pass.set_pipeline(&self.pipes.front);
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, &self.cam_group, &[]);
                pass.set_bind_group(2, &g, &[]);
                pass.draw(0..6 * self.faces, 0..instances);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core cloud cells"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &accum.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &reveal.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                    }),
                ],
                ..Default::default()
            });
            if draw {
                let mut entries = shared();
                entries.push((52, wgpu::BindingResource::TextureView(&front.view)));
                let g = group(gpu, "core cloud cells", &self.pipes.layout, &entries);
                pass.set_pipeline(&self.pipes.pipeline);
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, &self.cam_group, &[]);
                pass.set_bind_group(2, &g, &[]);
                pass.draw(0..6 * self.faces, 0..instances);
                self.stats.laps = instances;
            }
        }
        Some(CloudInputs { columns: &self.columns.as_ref()?.0, accum: &accum.view, reveal: &reveal.view })
    }
}

/// The eye `view` draws from: the perspective eye, or the picture's centre on the ray plane.
fn view_eye(view: &CoreView, size: (u32, u32)) -> [f32; 3] {
    let r = &view.rays;
    if r.dir_x.iter().any(|&x| x != 0.0) {
        r.origin
    } else {
        let c = |i: usize| r.origin[i] + 0.5 * size.0 as f32 * r.origin_x[i] + 0.5 * size.1 as f32 * r.origin_y[i];
        [c(0), c(1), c(2)]
    }
}
