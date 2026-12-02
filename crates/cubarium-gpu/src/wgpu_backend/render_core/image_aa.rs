//! IMAGE-AA (2026-12-01): single-frame "image-based" antialiasing of the displayed picture, a
//! development switch ([`ImageAa`], off by default): FXAA 3.11 (quality) or SMAA 1x, ported
//! from Bevy v0.20.1's WGSL (`image_aa/fxaa.wgsl`, `image_aa/smaa.wgsl` say what came from
//! where and what changed; the notices are in `image_aa/LICENSE.md`).
//!
//! Where it runs: last, over the picture the display resolve writes (after the temporal
//! resolve, the atmosphere, the weather, the particles and the bloom), before anything a host
//! draws over the frame. These filters want the final tonemapped, perceptual-space image (the
//! reference SMAA and FXAA read gamma-encoded colour; Bevy runs both after tonemapping, so
//! after its bloom). The core's picture has no tonemap: the display resolve sRGB-encodes the
//! linear colour into an 8-bit target, and that encoded picture is exactly what the filters
//! expect. With a filter on, the display resolve draws into this pass's own input
//! ([`Filter::input`], sRGB-encoded RGBA8, read through a non-sRGB view so the filters see the
//! encoded values), and the filter writes the core's sRGB picture.
//!
//! Edges for SMAA come from luma (the reference's default) or, as a variant, from the
//! renderer's surface words: the face direction and view depth each pixel's sample met, so
//! colour inside a face (the ground's specks, shadow edges) is never treated as an edge.
use super::{Gpu, entry, group, layout, sampled, uniform};

/// Which single-frame filter runs over the displayed picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageAa {
    /// None (today's picture, untouched).
    #[default]
    Off,
    /// FXAA 3.11, quality, Bevy's `High` thresholds (0.125 relative, 0.0312 absolute).
    Fxaa,
    /// SMAA 1x, Bevy's `High` preset, luma edges (threshold 0.1).
    Smaa,
    /// SMAA 1x with edges where the surface's face direction differs or its view depth jumps
    /// by more than [`SURFACE_DEPTH_STEP`] of the nearer.
    SmaaSurface,
}

impl ImageAa {
    /// The `light.image_aa` knob: 0 off, 1 FXAA, 2 SMAA (luma edges), 3 SMAA (surface edges);
    /// any other value is off.
    pub fn from_mode(mode: u32) -> Self {
        match mode {
            1 => Self::Fxaa,
            2 => Self::Smaa,
            3 => Self::SmaaSurface,
            _ => Self::Off,
        }
    }
}

/// [`ImageAa::SmaaSurface`]: the relative view-depth step between neighbouring pixels on the
/// same face direction that is an edge. A plane seen at ten degrees steps about 0.4 % a
/// pixel at 1440p, so a few percent separates a silhouette from its own ground.
pub const SURFACE_DEPTH_STEP: f32 = 0.03;

/// The input texture's format: the display resolve's own (it sRGB-encodes on write).
const INPUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// The view the filters read the encoded values through, and the view FXAA writes with.
pub const ENCODED: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const AREA: &[u8] = include_bytes!("image_aa/smaa_area.bin");
const SEARCH: &[u8] = include_bytes!("image_aa/smaa_search.bin");
pub const FXAA_SOURCE: &str = include_str!("image_aa/fxaa.wgsl");
pub const SMAA_SOURCE: &str = include_str!("image_aa/smaa.wgsl");

/// The counters' only write, in both shaders. A fragment shader that may write storage loses
/// early fragment tests (so SMAA's weight pass would run every pixel, the stencil applied
/// after it), so the app's pipelines are built from the source with it removed, and the
/// counted ones only for a counted frame.
const TALLY: &str = "if (counts.on != 0u) { atomicAdd(&counts.lanes[lane], n); }";

pub(in crate::wgpu_backend) fn source(base: &str, counted: bool) -> String {
    assert!(base.contains(TALLY), "the counter's write is where `TALLY` says");
    if counted { base.to_string() } else { base.replace(TALLY, "") }
}

/// Bytes the filter holds at `size` for `mode` (textures only; the lookup tables are SMAA's
/// 160 x 560 RG8 area and 64 x 16 R8 search texture). The stencil is counted at a byte a
/// pixel (a driver may pad it).
pub fn bytes_held(mode: ImageAa, size: (u32, u32)) -> u64 {
    let px = u64::from(size.0) * u64::from(size.1);
    match mode {
        ImageAa::Off => 0,
        ImageAa::Fxaa => 4 * px,
        ImageAa::Smaa | ImageAa::SmaaSurface => 4 * px + 2 * px + 4 * px + px + AREA.len() as u64 + SEARCH.len() as u64,
    }
}

struct Smaa {
    edge_luma: wgpu::RenderPipeline,
    edge_surface: wgpu::RenderPipeline,
    weight: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    common: wgpu::BindGroupLayout,
    edge_surface_layout: wgpu::BindGroupLayout,
    weight_layout: wgpu::BindGroupLayout,
    blend_layout: wgpu::BindGroupLayout,
    edge_empty: wgpu::BindGroup,
    edges: wgpu::TextureView,
    weights: wgpu::TextureView,
    stencil: wgpu::TextureView,
    area: wgpu::TextureView,
    search: wgpu::TextureView,
    info: wgpu::Buffer,
}

struct Fxaa {
    pipe: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// The filter's targets and pipelines at one output size (made again on a resize).
pub(super) struct Filter {
    pub(super) size: (u32, u32),
    /// The display resolve's target (tests write a picture into it directly).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) input_texture: wgpu::Texture,
    /// The display resolve's attachment (sRGB view: it encodes on write).
    pub(super) input: wgpu::TextureView,
    input_encoded: wgpu::TextureView,
    sampler: wgpu::Sampler,
    pub(super) counts: super::super::work_count::WorkCounter,
    fxaa: Option<Fxaa>,
    smaa: Option<Smaa>,
    /// Whether `fxaa` and `smaa` were built counting.
    counted: bool,
}

const FS: wgpu::ShaderStages = wgpu::ShaderStages::FRAGMENT;
const VF: wgpu::ShaderStages = wgpu::ShaderStages::VERTEX_FRAGMENT;

fn filterable() -> wgpu::BindingType {
    sampled(wgpu::TextureSampleType::Float { filterable: true }, wgpu::TextureViewDimension::D2)
}

fn texture2d(gpu: &Gpu, label: &str, size: (u32, u32), format: wgpu::TextureFormat, usage: wgpu::TextureUsages, views: &[wgpu::TextureFormat]) -> wgpu::Texture {
    gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: views,
    })
}

fn view_as(t: &wgpu::Texture, format: wgpu::TextureFormat) -> wgpu::TextureView {
    t.create_view(&wgpu::TextureViewDescriptor { format: Some(format), ..Default::default() })
}

fn pipeline(gpu: &Gpu, label: &str, layouts: &[Option<&wgpu::BindGroupLayout>], vertex: (&wgpu::ShaderModule, &str),
    fragment: (&wgpu::ShaderModule, &str), format: wgpu::TextureFormat, stencil: Option<wgpu::StencilFaceState>) -> wgpu::RenderPipeline {
    let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: layouts, immediate_size: 0 });
    crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: vertex.0, entry_point: Some(vertex.1), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState {
            module: fragment.0,
            entry_point: Some(fragment.1),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        primitive: Default::default(),
        depth_stencil: stencil.map(|face| wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Stencil8,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState { front: face, back: face, read_mask: 0xff, write_mask: 0xff },
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: gpu.disk_pipeline_cache(),
    })
}

impl Filter {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        use wgpu::TextureUsages as U;
        let input = texture2d(gpu, "image aa input", size, INPUT, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_DST, &[ENCODED]);
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image aa"), mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        Self {
            size,
            input: input.create_view(&Default::default()),
            input_encoded: view_as(&input, ENCODED),
            input_texture: input,
            sampler,
            counts: super::super::work_count::WorkCounter::new(gpu, "image aa work"),
            fxaa: None,
            smaa: None,
            counted: false,
        }
    }

    /// Pipelines for a counted frame, or the app's (see [`TALLY`]).
    fn build_for(&mut self, counted: bool) {
        if counted != self.counted {
            self.fxaa = None;
            self.smaa = None;
            self.counted = counted;
        }
    }

    fn fxaa(&mut self, gpu: &Gpu) {
        if self.fxaa.is_some() { return; }
        self.fxaa = Some({
            let layout = layout(gpu, "fxaa", &[
                entry(0, filterable(), FS),
                entry(1, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), FS),
                super::super::work_count::layout_entry(2, FS),
            ]);
            let vertex = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("fullscreen"),
                source: wgpu::ShaderSource::Wgsl(super::super::shader::Shader::Fullscreen.runtime_source().into()),
            });
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("fxaa"), source: wgpu::ShaderSource::Wgsl(source(FXAA_SOURCE, self.counted).into()),
            });
            let pipe = pipeline(gpu, "fxaa", &[Some(&layout)], (&vertex, "main"), (&module, "fragment"), ENCODED, None);
            Fxaa { pipe, layout }
        });
    }

    fn smaa(&mut self, gpu: &Gpu) {
        if self.smaa.is_some() { return; }
        let size = self.size;
        self.smaa = Some({
            use wgpu::TextureUsages as U;
            let tex = |b| entry(b, filterable(), FS);
            let common = layout(gpu, "smaa", &[
                tex(0), entry(1, uniform(false), VF),
                entry(2, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), FS),
                super::super::work_count::layout_entry(3, FS),
            ]);
            let edge_surface_layout = layout(gpu, "smaa surface edges", &[
                entry(0, sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), FS),
            ]);
            let edge_empty_layout = layout(gpu, "smaa luma edges", &[]);
            let weight_layout = layout(gpu, "smaa weights", &[tex(1), tex(2), tex(3)]);
            let blend_layout = layout(gpu, "smaa blend", &[tex(4), tex(5)]);
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("smaa"), source: wgpu::ShaderSource::Wgsl(source(SMAA_SOURCE, self.counted).into()),
            });
            let write = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always, fail_op: wgpu::StencilOperation::Replace,
                depth_fail_op: wgpu::StencilOperation::Replace, pass_op: wgpu::StencilOperation::Replace,
            };
            let test = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Equal, fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep, pass_op: wgpu::StencilOperation::Keep,
            };
            let edge_vs = (&module, "edge_detection_vertex_main");
            let edge_luma = pipeline(gpu, "smaa luma edges", &[Some(&common), Some(&edge_empty_layout)], edge_vs,
                (&module, "luma_edge_detection_fragment_main"), wgpu::TextureFormat::Rg8Unorm, Some(write));
            let edge_surface = pipeline(gpu, "smaa surface edges", &[Some(&common), Some(&edge_surface_layout)], edge_vs,
                (&module, "surface_edge_detection_fragment_main"), wgpu::TextureFormat::Rg8Unorm, Some(write));
            let weight = pipeline(gpu, "smaa weights", &[Some(&common), Some(&weight_layout)],
                (&module, "blending_weight_calculation_vertex_main"), (&module, "blending_weight_calculation_fragment_main"),
                wgpu::TextureFormat::Rgba8Unorm, Some(test));
            let blend = pipeline(gpu, "smaa blend", &[Some(&common), Some(&blend_layout)],
                (&module, "neighborhood_blending_vertex_main"), (&module, "neighborhood_blending_fragment_main"),
                INPUT, None);
            let edge_empty = group(gpu, "smaa luma edges", &edge_empty_layout, &[]);
            let rw = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
            let edges = texture2d(gpu, "smaa edges", size, wgpu::TextureFormat::Rg8Unorm, rw, &[]).create_view(&Default::default());
            let weights = texture2d(gpu, "smaa weights", size, wgpu::TextureFormat::Rgba8Unorm, rw, &[]).create_view(&Default::default());
            let stencil = texture2d(gpu, "smaa stencil", size, wgpu::TextureFormat::Stencil8, U::RENDER_ATTACHMENT, &[]).create_view(&Default::default());
            let lut = |label, dims: (u32, u32), format, bytes: &[u8], texel: u32| {
                let t = texture2d(gpu, label, dims, format, U::TEXTURE_BINDING | U::COPY_DST, &[]);
                gpu.queue.write_texture(t.as_image_copy(), bytes,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(dims.0 * texel), rows_per_image: Some(dims.1) },
                    wgpu::Extent3d { width: dims.0, height: dims.1, depth_or_array_layers: 1 });
                t.create_view(&Default::default())
            };
            let area = lut("smaa area", (160, 560), wgpu::TextureFormat::Rg8Unorm, AREA, 2);
            let search = lut("smaa search", (64, 16), wgpu::TextureFormat::R8Unorm, SEARCH, 1);
            let info = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("smaa info"), size: 32, mapped_at_creation: false,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let (w, h) = (size.0 as f32, size.1 as f32);
            gpu.queue.write_buffer(&info, 0, bytemuck::cast_slice(&[1. / w, 1. / h, w, h, w, h, SURFACE_DEPTH_STEP, 0.]));
            Smaa { edge_luma, edge_surface, weight, blend, common, edge_surface_layout, weight_layout, blend_layout, edge_empty,
                edges, weights, stencil, area, search, info }
        });
    }

    /// Filter [`Self::input`] into `output` (the core's sRGB picture, `output_encoded` its
    /// non-sRGB view). `surface`: the surface words and their size, for
    /// [`ImageAa::SmaaSurface`] (luma edges without them).
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, mode: ImageAa, output: &wgpu::TextureView,
        output_encoded: &wgpu::TextureView, surface: Option<(&wgpu::TextureView, (u32, u32))>, counting: bool) {
        self.counts.set(gpu, counting);
        self.counts.begin(gpu);
        self.build_for(counting);
        let attach = |view, load| Some(wgpu::RenderPassColorAttachment {
            view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        });
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let tv = wgpu::BindingResource::TextureView;
        match mode {
            ImageAa::Off => {}
            ImageAa::Fxaa => {
                self.fxaa(gpu);
                let f = self.fxaa.as_ref().unwrap();
                let bind = group(gpu, "fxaa", &f.layout, &[(0, tv(&self.input_encoded)),
                    (1, wgpu::BindingResource::Sampler(&self.sampler)), (2, self.counts.binding())]);
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("fxaa"), color_attachments: &[attach(output_encoded, clear)], ..Default::default()
                });
                pass.set_pipeline(&f.pipe);
                pass.set_bind_group(0, &bind, &[]);
                pass.draw(0..3, 0..1);
            }
            ImageAa::Smaa | ImageAa::SmaaSurface => {
                self.smaa(gpu);
                let s = self.smaa.as_ref().unwrap();
                if let Some((_, size)) = surface {
                    gpu.queue.write_buffer(&s.info, 16, bytemuck::cast_slice(&[size.0 as f32, size.1 as f32, SURFACE_DEPTH_STEP, 0.]));
                }
                let common = group(gpu, "smaa", &s.common, &[(0, tv(&self.input_encoded)), (1, s.info.as_entire_binding()),
                    (2, wgpu::BindingResource::Sampler(&self.sampler)), (3, self.counts.binding())]);
                let stencil = |load| Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &s.stencil, depth_ops: None, stencil_ops: Some(wgpu::Operations { load, store: wgpu::StoreOp::Store }),
                });
                {
                    let surface_group = surface.filter(|_| mode == ImageAa::SmaaSurface)
                        .map(|(view, _)| group(gpu, "smaa surface edges", &s.edge_surface_layout, &[(0, tv(view))]));
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("smaa edges"), color_attachments: &[attach(&s.edges, clear)],
                        depth_stencil_attachment: stencil(wgpu::LoadOp::Clear(0)), ..Default::default()
                    });
                    match &surface_group {
                        Some(g) => {
                            pass.set_pipeline(&s.edge_surface);
                            pass.set_bind_group(1, g, &[]);
                        }
                        None => {
                            pass.set_pipeline(&s.edge_luma);
                            pass.set_bind_group(1, &s.edge_empty, &[]);
                        }
                    }
                    pass.set_bind_group(0, &common, &[]);
                    pass.set_stencil_reference(1);
                    pass.draw(0..3, 0..1);
                }
                {
                    let g = group(gpu, "smaa weights", &s.weight_layout, &[(1, tv(&s.edges)), (2, tv(&s.search)), (3, tv(&s.area))]);
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("smaa weights"), color_attachments: &[attach(&s.weights, clear)],
                        depth_stencil_attachment: stencil(wgpu::LoadOp::Load), ..Default::default()
                    });
                    pass.set_pipeline(&s.weight);
                    pass.set_bind_group(0, &common, &[]);
                    pass.set_bind_group(1, &g, &[]);
                    pass.set_stencil_reference(1);
                    pass.draw(0..3, 0..1);
                }
                {
                    let g = group(gpu, "smaa blend", &s.blend_layout, &[(4, tv(&s.weights)), (5, tv(&self.input))]);
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("smaa blend"), color_attachments: &[attach(output, clear)], ..Default::default()
                    });
                    pass.set_pipeline(&s.blend);
                    pass.set_bind_group(0, &common, &[]);
                    pass.set_bind_group(1, &g, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        self.counts.finish(encoder);
    }
}
