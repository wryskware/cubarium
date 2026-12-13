//! **CLOUD-VOXELS**: the stored cloud cells ([`super::cloud_cells`]) on the GPU and drawn. Each
//! frame with clouds as volumes, before the atmosphere pass: the cells brought up to the weather
//! (filled again only when it changed, the faces uploaded only when the cells changed), then two
//! instanced draws of their faces (`shaders/rcore_cloud_cells.wgsl`, a lap of the map an
//! instance): the nearest face's depth at each pixel (CLOUD-VOXELS-LOOK), then the faces, each
//! weighed by how far behind that one it lies, into two images the atmosphere lays over the
//! picture; and the columns' buffer the atmosphere's shadows read.
//!
//! CLOUD-VOXELS-FINISH (Wrysk, 2026-12-07: "otherwise clouds shouldnt cost anything"): only the
//! chunks of faces ([`super::cloud_cells::Chunk`]) and laps of the map the view can see are
//! drawn ([`draws`]: a few box tests a frame); when it sees none (the eye under the layer
//! looking down past its floor) neither draw is recorded, their images are not touched, and
//! the atmosphere reads none of them: the ground's shadow lookup is all the clouds cost.
#![forbid(unsafe_code)]

use super::super::Gpu;
use super::camera::CoreView;
use super::cloud_cells::{Chunk, CloudCells, Fill, Frame, Synced, possible_chunks};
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
    /// Faces stored, laps drawn (instances with any face drawn), and bytes uploaded this frame.
    pub faces: u32,
    pub laps: u32,
    pub upload_bytes: u64,
    /// CLOUD-VOXELS-FINISH: draw calls a pass this frame, and faces drawn summed over the laps
    /// (each drawn twice: the nearest face's depth, then the faces).
    pub draws: u32,
    pub drawn_faces: u64,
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
    /// CLOUD-VOXELS-FINISH: the faces were drawn this frame (else `accum` and `reveal` hold
    /// nothing of it and the atmosphere reads neither).
    pub drawn: bool,
}

/// CLOUD-VOXELS-FINISH: one draw of the faces `faces` (indices into the stored faces) in
/// instance `lap` (`rcore_cloud_cells.wgsl`'s lap numbering).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draw {
    pub faces: std::ops::Range<u32>,
    pub lap: u32,
}

/// The laps the faces are drawn in round the eye (`rcore_cloud_cells.wgsl`'s `cc.laps` and
/// `cc.map`): `each` laps each side of the eye's in x and in z (z 0: a ring, one row), the map's
/// width and depth, the drift (voxels, +x) and the reach (voxels, 0 none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laps {
    pub each: [u32; 2],
    pub map: [f32; 2],
    pub drift: f32,
    pub reach: f32,
}

/// Whether box `lo..hi` (world voxels, before the bend) may show in `view` as the faces are
/// drawn: lowered by the most the bend lowers any of it ([`CoreView::bent_box`]), then not
/// wholly outside one side of the picture (2 % slack for the jitter) nor wholly behind the eye.
/// The faces' depth is set per vertex (`clip.z = w / 2`), so the near and far planes cut
/// nothing.
fn seen(view: &CoreView, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let (lo, hi) = view.bent_box(lo, hi);
    let mut all_out = 0b1_1111u32;
    for i in 0..8 {
        let p = [
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ];
        let c = super::camera::transform(&view.view_proj, p, 1.0);
        let w = 1.02 * c[3];
        let out = u32::from(c[0] < -w) | u32::from(c[0] > w) << 1 | u32::from(c[1] < -w) << 2 | u32::from(c[1] > w) << 3
            | u32::from(c[3] <= 0.0) << 4;
        all_out &= out;
        if all_out == 0 {
            return true;
        }
    }
    all_out == 0
}

/// Whether box `lo..hi` lies wholly past the reach from `eye` over the ground, by more than
/// its half diagonal (the shader drops a face whose middle is past the reach by more than its
/// own half diagonal; every face of the box is within the box).
fn past_reach(eye: [f32; 3], reach: f32, lo: [f32; 3], hi: [f32; 3]) -> bool {
    if reach <= 0.0 {
        return false;
    }
    let gap = |e: f32, a: f32, b: f32| (a - e).max(e - b).max(0.0);
    let (dx, dz) = (gap(eye[0], lo[0], hi[0]), gap(eye[2], lo[2], hi[2]));
    let half = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    dx.hypot(dz) > reach + half
}

/// CLOUD-VOXELS-FINISH: **the draws of the faces in `chunks` that `view` (its eye `eye`) can
/// see**, lap by lap as the shader numbers them, runs of neighbouring chunks of one lap joined
/// into one draw. A lap is tested whole first, then its chunks. Empty: no cloud face can show
/// (the eye under the layer looking down past its floor, or every face past the reach).
pub fn draws(chunks: &[Chunk], view: &CoreView, eye: [f32; 3], laps: Laps, out: &mut Vec<Draw>) {
    out.clear();
    let Some(first) = chunks.first() else { return };
    let (mut lo, mut hi) = (first.lo, first.hi);
    for c in chunks {
        for a in 0..3 {
            lo[a] = lo[a].min(c.lo[a]);
            hi[a] = hi[a].max(c.hi[a]);
        }
    }
    let [ex, ez] = laps.each.map(|n| n as i32);
    let [w, d] = laps.map;
    let wide = 2 * ex + 1;
    let lap_x = ((eye[0] - laps.drift) / w).floor() as i32;
    let lap_z = if ez > 0 { (eye[2] / d).floor() as i32 } else { 0 };
    for b in -ez..=ez {
        for a in -ex..=ex {
            let off = [laps.drift + (lap_x + a) as f32 * w, 0.0, if ez > 0 { (lap_z + b) as f32 * d } else { 0.0 }];
            let moved = |p: [f32; 3]| [p[0] + off[0], p[1], p[2] + off[2]];
            if past_reach(eye, laps.reach, moved(lo), moved(hi)) || !seen(view, moved(lo), moved(hi)) {
                continue;
            }
            let lap = ((b + ez) * wide + (a + ex)) as u32;
            for c in chunks {
                let (l, h) = (moved(c.lo), moved(c.hi));
                if past_reach(eye, laps.reach, l, h) || !seen(view, l, h) {
                    continue;
                }
                match out.last_mut() {
                    Some(last) if last.lap == lap && last.faces.end == c.first => last.faces.end = c.first + c.count,
                    _ => out.push(Draw { faces: c.first..c.first + c.count, lap }),
                }
            }
        }
    }
}

/// Test the full extent of each possible chunk with the draw pass's own lap, drift, reach,
/// bend and clip tests. One box for a whole lap would bend its near edge as much as its
/// farthest corner, often bringing it into view even when the camera looks straight down.
fn may_show(frame: &Frame, view: &CoreView, eye: [f32; 3], laps: Laps) -> bool {
    let mut possible = Vec::new();
    draws(&possible_chunks(frame), view, eye, laps, &mut possible);
    !possible.is_empty()
}

pub(super) struct CloudLayer {
    pipes: CloudPipelines,
    cam_buffer: wgpu::Buffer,
    cam_group: wgpu::BindGroup,
    cells: CloudCells,
    quads: Option<(wgpu::Buffer, u64)>,
    columns: Option<(wgpu::Buffer, u64)>,
    /// The images at their size: the accumulated colour, what is let through, the nearest face.
    targets: Option<((u32, u32), Image, Image, Image)>,
    bytes: Vec<u8>,
    /// This frame's draws ([`draws`]).
    draws: Vec<Draw>,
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
            columns: None,
            targets: None,
            bytes: Vec::new(),
            draws: Vec::new(),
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

    /// The columns always follow the weather. The faces can wait until they might show.
    fn sync(&mut self, gpu: &Gpu, fill: Option<&Fill>, sun: Option<[f32; 3]>, may_draw: impl FnOnce(&Frame) -> bool) -> u64 {
        let synced = self.cells.sync_grid(fill, sun);
        if synced == Synced::None {
            self.quads = None;
            self.columns = None;
            self.targets = None;
        }
        let mut up = 0;
        if synced == Synced::Columns {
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
        }
        if self.cells.sync_faces(may_draw) {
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
        }
        up
    }

    /// Draw the cells' faces through `view` at `size` into this pass's images (cleared first),
    /// for the atmosphere pass that follows; `colour` and `surface` are the atmosphere's own
    /// inputs, `sky` its block (written this frame). `reach` is how far from the eye faces are
    /// drawn, ground voxels (the land's full haze distance; 0 none). Returns the atmosphere's
    /// cloud inputs, or `None` when clouds are not drawn as volumes.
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
        reach: f32,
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
        // The laps round the eye the reach can see (a lap past it each side for the faces
        // that straddle it).
        let eye = view_eye(view, size);
        let (w, d) = (map[0].max(1) as f32, map[2].max(1) as f32);
        let reach = if reach.is_finite() { reach.max(0.0) } else { 0.0 };
        let laps_x = (reach / w).ceil() + 1.0;
        let laps_z = if wrap_z { (reach / d).ceil() + 1.0 } else { 0.0 };
        let laps = Laps { each: [laps_x as u32, laps_z as u32], map: [w, d], drift, reach };
        let upload_bytes = self.sync(gpu, fill.as_ref(), lit.then_some(sun), |frame| {
            clouds.view != CloudView::Off && may_show(frame, view, eye, laps)
        });
        self.stats = CloudStats {
            faces: self.cells.quads().len() as u32,
            laps: 0,
            upload_bytes,
            fills: self.cells.fills,
            walks: self.cells.walks,
            meshes: self.cells.meshes,
            cells_ms: t0.elapsed().as_secs_f64() * 1e3,
            ..CloudStats::default()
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
        // CLOUD-VOXELS-FINISH: only the chunks and laps the view can see.
        if clouds.view != CloudView::Off && !self.cells.chunks().is_empty() {
            draws(self.cells.chunks(), view, eye, laps, &mut self.draws);
        } else {
            self.draws.clear();
        }
        let (_, accum, reveal, front) = self.targets.as_ref().unwrap();
        let columns = &self.columns.as_ref()?.0;
        if self.draws.is_empty() {
            return Some(CloudInputs { columns, accum: &accum.view, reveal: &reveal.view, drawn: false });
        }
        let mut seen_laps: Vec<u32> = self.draws.iter().map(|d| d.lap).collect();
        seen_laps.dedup();
        self.stats.laps = seen_laps.len() as u32;
        self.stats.draws = self.draws.len() as u32;
        self.stats.drawn_faces = self.draws.iter().map(|d| u64::from(d.faces.end - d.faces.start)).sum();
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
            let g = group(gpu, "core cloud front", &self.pipes.front_layout, &shared());
            pass.set_pipeline(&self.pipes.front);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            pass.set_bind_group(2, &g, &[]);
            for d in &self.draws {
                pass.draw(6 * d.faces.start..6 * d.faces.end, d.lap..d.lap + 1);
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
            let mut entries = shared();
            entries.push((52, wgpu::BindingResource::TextureView(&front.view)));
            let g = group(gpu, "core cloud cells", &self.pipes.layout, &entries);
            pass.set_pipeline(&self.pipes.pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            pass.set_bind_group(2, &g, &[]);
            for d in &self.draws {
                pass.draw(6 * d.faces.start..6 * d.faces.end, d.lap..d.lap + 1);
            }
        }
        Some(CloudInputs { columns, accum: &accum.view, reveal: &reveal.view, drawn: true })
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

#[cfg(test)]
mod tests {
    use super::super::camera::{CoreCamera, Projection};
    use super::super::cloud_cells::{chunked, mesh, CloudGrid, Fill, Quad};
    use super::super::clouds::CloudLook;
    use super::super::horizon::Bend;
    use super::*;

    const MAP: [u32; 3] = [256, 64, 256];
    const SIZE: (u32, u32) = (320, 180);

    /// A patchy torus grid (floor at y 72, 24 thick, cells of 8) and its faces in chunks.
    fn cells() -> (CloudGrid, Vec<Quad>, Vec<Chunk>) {
        let fill = Fill { look: CloudLook::Blocky, map: MAP, wrap_z: true, base: 8.0, thickness: 24.0, size: 48.0, cell: 8.0, cover: 0.6, storm: 0.0 };
        let grid = CloudGrid::fill(&fill);
        let (quads, chunks) = chunked(&grid.frame, mesh(&grid));
        (grid, quads, chunks)
    }

    fn cam(focus: [f32; 3], yaw_deg: f32, pitch_deg: f32, zoom: f32) -> CoreCamera {
        CoreCamera { focus, yaw_deg, pitch_deg, zoom, projection: Projection::Perspective { fov_y_deg: 35.0 }, slice: None }
    }

    fn laps(reach: f32) -> Laps {
        let (w, d) = (MAP[0] as f32, MAP[2] as f32);
        Laps { each: [(reach / w).ceil() as u32 + 1, (reach / d).ceil() as u32 + 1], map: [w, d], drift: 37.0, reach }
    }

    /// The faces each draw covers, as (lap, face) pairs.
    fn covered(d: &[Draw]) -> std::collections::BTreeSet<(u32, u32)> {
        d.iter().flat_map(|d| d.faces.clone().map(move |f| (d.lap, f))).collect()
    }

    #[test]
    fn the_pre_mesh_test_contains_every_drawable_chunk() {
        // A partial last x chunk, stretched cells, and an exact last z row on a ring.
        for wrap_z in [false, true] {
            let map = [147, 64, 128];
            let frame = Frame::of(map, 8.0, 24.0, 8.0);
            let mut grid = CloudGrid::empty(frame, wrap_z);
            for z in 0..frame.n[2] as i32 {
                for x in 0..frame.n[0] as i32 {
                    grid.set(x, (x + z) % 3, z, 255);
                }
            }
            let (_, chunks) = chunked(&frame, mesh(&grid));
            let possible = possible_chunks(&frame);
            for c in &chunks {
                assert!(possible.iter().any(|p| (0..3).all(|a| p.lo[a] <= c.lo[a] && p.hi[a] >= c.hi[a])));
            }
            let focus = [69.0, 4.0, 62.0];
            let l = Laps { each: [4, if wrap_z { 5 } else { 0 }], map: [147., 128.], drift: -320.25, reach: 400. };
            let bend = Bend { at: [focus[0], focus[2]], k: 1.0 / 4000.0, flat: 64.0 };
            let down = cam(focus, 37., 60., 30.).view(SIZE).with_bend(bend);
            assert!(!may_show(&frame, &down, view_eye(&down, SIZE), l));
            for camera in [cam(focus, 32., -25., 40.), CoreCamera::orthographic(focus, 10., 90., 64.)] {
                let view = camera.view(SIZE).with_bend(bend);
                let eye = view_eye(&view, SIZE);
                let mut actual = Vec::new();
                draws(&chunks, &view, eye, l, &mut actual);
                assert!(!actual.is_empty());
                assert!(may_show(&frame, &view, eye, l));
            }
        }
    }

    #[test]
    fn chunks_hold_every_face_once_inside_their_box() {
        let (grid, quads, chunks) = cells();
        let mut before = mesh(&grid);
        let mut after = quads.clone();
        let key = |q: &Quad| (q.axis, q.at, q.size, q.sign);
        before.sort_by_key(key);
        after.sort_by_key(key);
        assert_eq!(before, after, "chunking only reorders the faces");
        let mut next = 0;
        for c in &chunks {
            assert_eq!(c.first, next, "the chunks run back to back");
            for q in &quads[c.first as usize..(c.first + c.count) as usize] {
                let (lo, hi) = q.bounds(&grid.frame);
                assert!((0..3).all(|a| lo[a] >= c.lo[a] && hi[a] <= c.hi[a]), "{q:?} outside its chunk {c:?}");
            }
            next += c.count;
        }
        assert_eq!(next as usize, quads.len());
        assert!(chunks.len() > 4, "a 256 map of 64-voxel chunks has more than four: {}", chunks.len());
    }

    /// Every face a per-face test finds in view is drawn, and a view of part of the sky draws
    /// fewer faces than every lap holds.
    #[test]
    fn the_draws_hold_every_face_in_view_and_skip_the_rest() {
        let (grid, quads, chunks) = cells();
        let reach = 400.0;
        let l = laps(reach);
        let floor = grid.frame.floor;
        for (what, c) in [("looking up at the layer", cam([128.0, 40.0, 128.0], 30.0, -25.0, 60.0)),
            ("looking along it from the side", cam([128.0, 60.0, 128.0], 200.0, -5.0, 120.0))] {
            let view = c.view(SIZE).with_bend(Bend { at: [128.0, 128.0], k: 1.0 / 4000.0, flat: 64.0 });
            let eye = c.eye();
            assert!(eye[1] < floor, "{what}: the eye is under the layer");
            let mut out = Vec::new();
            draws(&chunks, &view, eye, l, &mut out);
            let got = covered(&out);
            let wide = 2 * l.each[0] as i32 + 1;
            let mut want = 0;
            for b in -(l.each[1] as i32)..=l.each[1] as i32 {
                for a in -(l.each[0] as i32)..=l.each[0] as i32 {
                    let lap = ((b + l.each[1] as i32) * wide + a + l.each[0] as i32) as u32;
                    let off = [l.drift + (((eye[0] - l.drift) / l.map[0]).floor() + a as f32) * l.map[0], 0.0,
                        ((eye[2] / l.map[1]).floor() + b as f32) * l.map[1]];
                    for (f, q) in quads.iter().enumerate() {
                        let (lo, hi) = q.bounds(&grid.frame);
                        let (lo, hi) = ([lo[0] + off[0], lo[1], lo[2] + off[2]], [hi[0] + off[0], hi[1], hi[2] + off[2]]);
                        if !past_reach(eye, reach, lo, hi) && seen(&view, lo, hi) {
                            want += 1;
                            assert!(got.contains(&(lap, f as u32)), "{what}: face {f} of lap {lap} shows and is not drawn");
                        }
                    }
                }
            }
            assert!(want > 0, "{what}: some face shows");
            let laps_all = ((2 * l.each[0] + 1) * (2 * l.each[1] + 1)) as usize;
            assert!(got.len() < quads.len() * laps_all / 2, "{what}: {} of {} faces drawn", got.len(), quads.len() * laps_all);
        }
    }

    /// The eye under the layer looking down past its floor sees no cloud: nothing is drawn,
    /// on flat land and under the horizon's bend.
    #[test]
    fn looking_down_under_the_layer_draws_nothing() {
        let (_, _, chunks) = cells();
        for bend in [Bend::default(), Bend { at: [128.0, 128.0], k: 1.0 / 4000.0, flat: 64.0 }] {
            for (pitch, zoom) in [(60.0, 40.0), (35.0, 30.0)] {
                let c = cam([128.0, 4.0, 128.0], 0.0, pitch, zoom);
                let view = c.view(SIZE).with_bend(bend);
                let mut out = Vec::new();
                draws(&chunks, &view, c.eye(), laps(400.0), &mut out);
                assert!(out.is_empty(), "pitch {pitch}, bend {bend:?}: {} draws", out.len());
            }
        }
        // The same eye turned to look up draws.
        let c = cam([128.0, 40.0, 128.0], 0.0, -30.0, 40.0);
        let mut out = Vec::new();
        draws(&chunks, &c.view(SIZE), c.eye(), laps(400.0), &mut out);
        assert!(!out.is_empty(), "looking up draws the layer");
    }

    /// A shorter reach draws fewer faces, and neighbouring chunks of one lap are one draw.
    #[test]
    fn a_shorter_reach_draws_less_and_neighbouring_chunks_join() {
        let (_, _, chunks) = cells();
        let c = cam([128.0, 40.0, 128.0], 0.0, -10.0, 40.0);
        let mut near = Vec::new();
        let mut far = Vec::new();
        draws(&chunks, &c.view(SIZE), c.eye(), laps(100.0), &mut near);
        draws(&chunks, &c.view(SIZE), c.eye(), laps(600.0), &mut far);
        let (n, f) = (covered(&near).len(), covered(&far).len());
        assert!(n > 0 && n < f, "reach 100 draws {n} faces, reach 600 {f}");
        for w in far.windows(2) {
            assert!(!(w[0].lap == w[1].lap && w[0].faces.end == w[1].faces.start), "joinable draws left apart: {w:?}");
        }
    }
}
