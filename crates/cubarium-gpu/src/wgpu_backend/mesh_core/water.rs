//! WATER-RASTER (2026-10-20, `design/render-architecture-2026-10-20.md` §1.3): the render
//! core's water drawn from rastered surfaces, on either primary, after the life passes.
//!
//! 1. **Build** (`rcore_water_pass.wgsl`'s `waterBuild`, whenever the water was uploaded, the
//!    slicer moved or the falling-water look changed): every face of RC-WATER's water volume
//!    open to air, one quad a cell face, appended on the GPU over the 4^3 bricks holding water;
//!    the head of the buffer is the raster's indirect draw.
//! 2. **Raster** (`mesh_water.wgsl`): the quads into a visibility layer at the primary's
//!    samples (the mesh's own count, or 4 on the ray primary, 1 with its antialiasing off),
//!    depth-tested against the terrain: the mesh primary's depth buffer, or a fresh one whose
//!    fragments behind the ray primary's view depth are dropped. Every ring lap in view.
//! 3. **Shade** (`waterShade`, every pixel, over storage-buffer copies of the core's images:
//!    the world's inputs leave a pass two images): each distinct entry texel among a pixel's
//!    samples walked from where the raster met it with RC-WATER's functions, its surface terms
//!    worked once a workgroup (they depend on the texel alone, but for the mirror's share), the
//!    mirror traced along each sample's own reflected ray (the 3x3 reference does; once a pixel
//!    left the reflections' silhouettes aliased past the parity bound), a hit's shade worked
//!    once a workgroup, each sample's water laid over its own floor colour, the pixel the
//!    coverage-weighted mean, the life layer over it where it is in front of the surface. A
//!    pixel that needs more (more than two entry texels or planes, a floor texel no mesh pass
//!    shaded nearby, life under the surface, a third mirror texel) is listed for
//!    **`waterExtra`** (indirect), which does every case. They write the final colour (copied
//!    into the core's), the centre colour with its water, the water's view depth and the
//!    surface (the bloom's emitter light through the water; the wet flag).
#![forbid(unsafe_code)]

use std::collections::HashMap;

use anyhow::Result;

use super::super::Gpu;
use super::super::render_core::CoreView;
use super::{DEPTH, Image, LAP_STRIDE, LAPS, MeshPipelines, VIS, entry, group, image, in_view, layout, storage, texture, uniform};

/// The water layer's kernels, composed after the mesh shade's source.
pub(crate) const WATER: &str = include_str!("../../../shaders/rcore_water_pass.wgsl");
pub(crate) const RASTER: &str = include_str!("../../../shaders/mesh_water.wgsl");

/// Quads the builder may write per column of the world (`W x D`).
const QUADS_PER_COLUMN: u64 = 4;

/// The water layer's pipelines (within [`MeshPipelines`]): its layouts always, the pipelines
/// as they are first needed or warmed.
#[derive(Clone)]
pub(crate) struct WaterPipelines {
    build_layout: wgpu::BindGroupLayout,
    /// The shades' group 2, one sample and multisampled: the every-pixel pass's (the list it
    /// appends to, read-write) and the listed pixels' (the list read-only, beside its use as
    /// the indirect arguments).
    shade_layouts: [wgpu::BindGroupLayout; 2],
    extra_layouts: [wgpu::BindGroupLayout; 2],
    raster_layout: wgpu::BindGroupLayout,
    raster_pl: wgpu::PipelineLayout,
    raster_module: wgpu::ShaderModule,
    build: Option<wgpu::ComputePipeline>,
    /// The every-pixel shade and the listed pixels' (`waterShade`, `waterExtra`), one sample
    /// and multisampled.
    shades: [Option<wgpu::ComputePipeline>; 2],
    extras: [Option<wgpu::ComputePipeline>; 2],
    rasters: HashMap<(u32, bool), wgpu::RenderPipeline>,
}

impl WaterPipelines {
    pub(crate) fn new(gpu: &Gpu, raster_cam_layout: &wgpu::BindGroupLayout, lap_layout: &wgpu::BindGroupLayout) -> Self {
        use wgpu::ShaderStages as St;
        use wgpu::TextureFormat as F;
        let cs = St::COMPUTE;
        let rw = |read_only: bool| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let f2 = || texture(wgpu::TextureSampleType::Float { filterable: false }, false, wgpu::TextureViewDimension::D2);
        let u2 = |ms: bool| texture(wgpu::TextureSampleType::Uint, ms, wgpu::TextureViewDimension::D2);
        let build_layout = layout(gpu, "water build", &[entry(29, rw(false), cs)]);
        // The world's inputs leave the pass two images (the visibilities); the core's images
        // come as storage-buffer copies.
        let shade_layout = |ms: bool, extra: bool| {
            let list = if extra { entry(4, rw(true), cs) } else { entry(31, rw(false), cs) };
            layout(gpu, if extra { "water extra" } else { "water shade" }, &[
                entry(8, u2(ms), cs),
                entry(11, rw(false), cs),
                entry(15, uniform(false), cs),
                entry(20, u2(ms), cs),
                entry(21, rw(true), cs),
                entry(22, rw(true), cs),
                entry(23, rw(true), cs),
                entry(30, rw(true), cs),
                list,
                entry(24, storage(F::Rgba16Float), cs),
                entry(25, storage(F::Rgba16Float), cs),
                entry(26, storage(F::R32Float), cs),
                entry(27, storage(F::Rgba32Uint), cs),
                entry(28, uniform(false), cs),
            ])
        };
        let shade_layouts = [false, true].map(|ms| shade_layout(ms, false));
        let extra_layouts = [false, true].map(|ms| shade_layout(ms, true));
        let raster_layout = layout(gpu, "water raster", &[
            entry(0, rw(true), St::VERTEX),
            entry(1, f2(), St::FRAGMENT),
            entry(2, uniform(false), St::VERTEX_FRAGMENT),
        ]);
        let raster_pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water raster"),
            bind_group_layouts: &[Some(raster_cam_layout), Some(lap_layout), Some(&raster_layout)],
            immediate_size: 0,
        });
        let raster_module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water raster"),
            source: wgpu::ShaderSource::Wgsl(RASTER.into()),
        });
        Self {
            build_layout,
            shade_layouts,
            extra_layouts,
            raster_layout,
            raster_pl,
            raster_module,
            build: None,
            shades: [None, None],
            extras: [None, None],
            rasters: HashMap::new(),
        }
    }
}

impl MeshPipelines {
    fn water_compute(&self, gpu: &Gpu, label: &str, entry_point: &str, ms: bool, group2: &wgpu::BindGroupLayout) -> wgpu::ComputePipeline {
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&self.world_layout), Some(&self.cam_layout), Some(group2)],
            immediate_size: 0,
        });
        let constants: Vec<(&str, f64)> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            module: &self.shade_modules[usize::from(ms)],
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            cache: gpu.disk_cache.as_ref().map(|c| &c.cache),
        })
    }

    pub(crate) fn make_water_build(&self, gpu: &Gpu) -> wgpu::ComputePipeline {
        self.water_compute(gpu, "water build", "waterBuild", true, &self.water.build_layout)
    }

    pub(crate) fn make_water_shade(&self, gpu: &Gpu, ms: bool, extra: bool) -> wgpu::ComputePipeline {
        let (label, entry, layouts) = if extra {
            ("water extra", "waterExtra", &self.water.extra_layouts)
        } else {
            ("water shade", "waterShade", &self.water.shade_layouts)
        };
        self.water_compute(gpu, label, entry, ms, &layouts[usize::from(ms)])
    }

    pub(crate) fn make_water_raster(&self, gpu: &Gpu, samples: u32, ray: bool) -> wgpu::RenderPipeline {
        let w = &self.water;
        let constants = [("RAY_DEPTH", if ray { 1.0 } else { 0.0 })];
        gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water raster"),
            layout: Some(&w.raster_pl),
            vertex: wgpu::VertexState {
                module: &w.raster_module,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &w.raster_module,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: VIS,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // Both sides: a box seen from inside (a camera under the surface) still has a face.
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview_mask: None,
            cache: gpu.disk_cache.as_ref().map(|c| &c.cache),
        })
    }

    /// The water pipelines a frame at `samples` on the mesh (`ray` false) or ray primary uses,
    /// compiled now if they were not.
    fn water_ready(&mut self, gpu: &Gpu, samples: u32, ray: bool) {
        if self.water.build.is_none() {
            self.water.build = Some(self.make_water_build(gpu));
        }
        let ms = samples > 1;
        if self.water.shades[usize::from(ms)].is_none() {
            self.water.shades[usize::from(ms)] = Some(self.make_water_shade(gpu, ms, false));
        }
        if self.water.extras[usize::from(ms)].is_none() {
            self.water.extras[usize::from(ms)] = Some(self.make_water_shade(gpu, ms, true));
        }
        if !self.water.rasters.contains_key(&(samples, ray)) {
            let r = self.make_water_raster(gpu, samples, ray);
            self.water.rasters.insert((samples, ray), r);
        }
    }

    /// Warm the water pipelines the app draws with (the mesh at `samples`, and the ray primary
    /// at 4), the two shades each on a thread of their own beside the build.
    pub(crate) fn warm_water(&mut self, gpu: &Gpu, samples: u32) -> Result<()> {
        let ms = samples > 1;
        let (shade, extra, build) = std::thread::scope(|s| {
            let p = &*self;
            let spawn = |name: &str, extra: bool| {
                std::thread::Builder::new()
                    .name(name.into())
                    .spawn_scoped(s, move || gpu.validated("water shade", || Ok(p.make_water_shade(gpu, ms, extra))))
            };
            let (shade, extra) = (spawn("cubarium-water-shade", false), spawn("cubarium-water-extra", true));
            let build = gpu.validated("water build", || Ok(p.make_water_build(gpu)));
            let join = |t: std::io::Result<std::thread::ScopedJoinHandle<'_, Result<wgpu::ComputePipeline>>>, extra: bool| match t {
                Ok(t) => t.join().map_err(|_| anyhow::anyhow!("the water shade compile panicked")).and_then(|r| r),
                Err(_) => gpu.validated("water shade", || Ok(p.make_water_shade(gpu, ms, extra))),
            };
            (join(shade, false), join(extra, true), build)
        });
        self.water.shades[usize::from(ms)] = Some(shade?);
        self.water.extras[usize::from(ms)] = Some(extra?);
        self.water.build = Some(build?);
        for (n, ray) in [(samples, false), (4, true)] {
            let r = gpu.validated("water raster", || Ok(self.make_water_raster(gpu, n, ray)))?;
            self.water.rasters.insert((n, ray), r);
        }
        Ok(())
    }
}

/// The render core's images the water layer reads and writes, at the picture's size.
pub(crate) struct WaterIo<'a> {
    /// The centre colour (the mesh's main texel), the antialiased dry picture, the life layer
    /// (premultiplied; drawn this frame or not) and the surface after the life passes, all
    /// rgba16float but the surface (rgba32uint); the core's view depth.
    pub colour: &'a wgpu::Texture,
    pub final_: &'a wgpu::Texture,
    pub life: &'a wgpu::Texture,
    pub life_drawn: bool,
    pub surface: &'a wgpu::Texture,
    pub depth: &'a wgpu::TextureView,
    /// What the shade writes: the final colour, the centre colour with its water, the water's
    /// view depth and the surface.
    pub out_final: &'a wgpu::TextureView,
    pub out_centre: &'a wgpu::TextureView,
    pub out_water: &'a wgpu::TextureView,
    pub out_surface: &'a wgpu::TextureView,
    /// The sky passes' camera block (their sky in the mirror).
    pub sky: &'a wgpu::Buffer,
}

/// The mesh primary's own images the water reads: its visibility, its depth buffer (the water
/// tests against it) and its main texels' keys, at `samples`.
pub(crate) struct MeshInputs<'a> {
    pub vis: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub keys: &'a wgpu::Buffer,
    /// Bumped whenever the mesh makes these anew (a sample or size switch): the key of the
    /// groups that bind them.
    pub epoch: u64,
}

/// What one frame of the water layer draws.
pub(crate) struct WaterFrame<'a> {
    pub view: &'a CoreView,
    pub size: (u32, u32),
    pub samples: u32,
    /// The falling-water look's code (`StreamLook`), which the boxes depend on.
    pub look: u32,
    /// Texels a voxel.
    pub s: u32,
    pub sky_on: bool,
    /// Which allocation of the core's targets these are (ASTRA D2: part of the key, so the
    /// groups rebind however many frames the water sat out while they were replaced).
    pub generation: u64,
}

struct Targets {
    key: ((u32, u32), u32, Option<u64>, u64),
    vis: Image,
    depth: Option<Image>,
    /// The copies the shade reads (rows of `rows.0` texels; the surface's `rows.1`), and the
    /// pixels it leaves to the extra pass.
    copies: [wgpu::Buffer; 4],
    list: wgpu::Buffer,
    rows: (u32, u32),
    raster_group: wgpu::BindGroup,
    shade_group: wgpu::BindGroup,
    extra_group: wgpu::BindGroup,
}

/// Texels a row of a `bpp`-byte image's copy into a buffer holds (rows padded to 256 bytes).
fn row_texels(width: u32, bpp: u32) -> u32 {
    (width * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) / bpp
}

/// The water layer of one render core ([`super::super::render_core::RenderCore`]).
pub struct WaterLayer {
    world: [u32; 3],
    quads: wgpu::Buffer,
    build_group: wgpu::BindGroup,
    raster_cam: wgpu::Buffer,
    raster_cam_group: wgpu::BindGroup,
    laps_group: wgpu::BindGroup,
    raster_k: wgpu::Buffer,
    shade_k: wgpu::Buffer,
    dummy_vis: [Image; 2],
    dummy_keys: wgpu::Buffer,
    /// The visible top and look the quads were built for, and whether the water changed since.
    built: Option<(u32, u32)>,
    stale: bool,
    /// Whether 4x visibility and depth are supported (the ray primary's samples).
    msaa: bool,
    targets: Option<Targets>,
    /// The extra pass's list head, copied each frame (how many pixels it took).
    head_read: wgpu::Buffer,
}

impl WaterLayer {
    pub(crate) fn new(gpu: &Gpu, pipes: &MeshPipelines, world: [u32; 3]) -> Self {
        let quads_bytes = 16 + 8 * QUADS_PER_COLUMN * u64::from(world[0]) * u64::from(world[2]);
        let quads = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water quads"),
            size: quads_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let build_group = group(gpu, "water build", &pipes.water.build_layout, &[(29, quads.as_entire_binding())]);
        let uniform_buffer = |label: &str, size: u64| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let raster_cam = uniform_buffer("water raster camera", 80);
        let raster_cam_group = group(gpu, "water raster camera", &pipes.raster_cam_layout, &[(0, raster_cam.as_entire_binding())]);
        let laps = uniform_buffer("water laps", LAP_STRIDE * (2 * LAPS) as u64);
        let mut lap_bytes = vec![0u8; (LAP_STRIDE * (2 * LAPS) as u64) as usize];
        for i in 0..2 * LAPS {
            let v = (i - LAPS) as f32;
            lap_bytes[i as usize * LAP_STRIDE as usize..][..4].copy_from_slice(&v.to_le_bytes());
        }
        gpu.queue.write_buffer(&laps, 0, &lap_bytes);
        let laps_group = group(gpu, "water lap", &pipes.lap_layout, &[(
            0,
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &laps,
                offset: 0,
                size: wgpu::BufferSize::new(16),
            }),
        )]);
        let ok = |n: u32| {
            let f = |t: wgpu::TextureFormat| gpu.adapter.get_texture_format_features(t).flags.sample_count_supported(n);
            f(VIS) && f(DEPTH)
        };
        let msaa = ok(4);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let dummy_vis = [1, if msaa { 4 } else { 1 }].map(|n| image(gpu, "water no terrain", (1, 1), n, VIS, usage));
        let dummy_keys = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water no keys"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Self {
            world,
            quads,
            build_group,
            raster_cam,
            raster_cam_group,
            laps_group,
            raster_k: uniform_buffer("water raster block", 32),
            shade_k: uniform_buffer("water shade block", 96),
            dummy_vis,
            dummy_keys,
            built: None,
            stale: true,
            msaa,
            targets: None,
            head_read: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("water extra count"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
        }
    }

    /// The water was uploaded again: rebuild its quads at the next frame.
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// The samples the water draws with on the ray primary: 4 (its edges antialiased by
    /// coverage), or 1 with the primary's antialiasing off (one ray a pixel).
    pub(crate) fn ray_samples(&self, antialiased: bool) -> u32 {
        if antialiased && self.msaa { 4 } else { 1 }
    }

    /// The ring laps of the world in `view` up to the visible top.
    fn laps(&self, view: &CoreView, top: u32) -> Vec<i32> {
        let [w, _, d] = self.world;
        let wf = w as f32;
        let centre = (view.rays.origin[0] / wf).floor() as i32;
        let span = (view.rays.reach / wf).ceil() as i32 + 1;
        ((centre - span).max(-LAPS)..=(centre + span).min(LAPS - 1))
            .filter(|&lap| {
                let dx = lap as f32 * wf;
                in_view(&view.view_proj, [dx, 0.0, 0.0], [dx + wf, top as f32, d as f32])
            })
            .collect()
    }

    fn ensure_targets(&mut self, gpu: &Gpu, pipes: &MeshPipelines, f: &WaterFrame<'_>, io: &WaterIo<'_>, mesh: Option<&MeshInputs<'_>>) {
        let key = (f.size, f.samples, mesh.map(|m| m.epoch), f.generation);
        if self.targets.as_ref().is_some_and(|t| t.key == key) {
            return;
        }
        use wgpu::TextureUsages as U;
        let vis = image(gpu, "water visibility", f.size, f.samples, VIS, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let depth = mesh.is_none().then(|| image(gpu, "water depth buffer", f.size, f.samples, DEPTH, U::RENDER_ATTACHMENT));
        let rows = (row_texels(f.size.0, 8), row_texels(f.size.0, 16));
        let copy = |label: &str, bytes: u64| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes * u64::from(f.size.1),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let copies = [
            copy("water dry picture", 8 * u64::from(rows.0)),
            copy("water life layer", 8 * u64::from(rows.0)),
            copy("water surface", 16 * u64::from(rows.1)),
            copy("water centre colour", 8 * u64::from(rows.0)),
        ];
        let list = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water extra list"),
            size: 16 + 4 * u64::from(f.size.0) * u64::from(f.size.1),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let tv = wgpu::BindingResource::TextureView;
        let raster_group = group(gpu, "water raster", &pipes.water.raster_layout, &[
            (0, self.quads.as_entire_binding()),
            (1, tv(io.depth)),
            (2, self.raster_k.as_entire_binding()),
        ]);
        let ms = f.samples > 1;
        let (terrain, keys) = match mesh {
            Some(m) => (m.vis, m.keys),
            None => (&self.dummy_vis[usize::from(ms)].view, &self.dummy_keys),
        };
        let shade_group = |extra: bool| {
            let layouts = if extra { &pipes.water.extra_layouts } else { &pipes.water.shade_layouts };
            group(gpu, if extra { "water extra" } else { "water shade" }, &layouts[usize::from(ms)], &[
                (8, tv(terrain)),
                (11, keys.as_entire_binding()),
                (15, io.sky.as_entire_binding()),
                (20, tv(&vis.view)),
                (21, copies[0].as_entire_binding()),
                (22, copies[1].as_entire_binding()),
                (23, copies[2].as_entire_binding()),
                (30, copies[3].as_entire_binding()),
                (if extra { 4 } else { 31 }, list.as_entire_binding()),
                (24, tv(io.out_final)),
                (25, tv(io.out_centre)),
                (26, tv(io.out_water)),
                (27, tv(io.out_surface)),
                (28, self.shade_k.as_entire_binding()),
            ])
        };
        let (shade_group, extra_group) = (shade_group(false), shade_group(true));
        self.targets = Some(Targets { key, vis, depth, copies, list, rows, raster_group, shade_group, extra_group });
    }

    /// The build (when the water changed), the raster and the shades into `encoder`; stamps
    /// 0 after the raster, 2 after the every-pixel shade and 1 after the listed pixels'.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        pipes: &mut MeshPipelines,
        world: &wgpu::BindGroup,
        cam_group: &wgpu::BindGroup,
        f: WaterFrame<'_>,
        io: WaterIo<'_>,
        mesh: Option<MeshInputs<'_>>,
        stamp: &dyn Fn(&mut wgpu::CommandEncoder, u32),
    ) -> Result<()> {
        anyhow::ensure!(matches!(f.samples, 1 | 4 | 8), "the water draws 1, 4 or 8 samples, not {}", f.samples);
        anyhow::ensure!(f.samples == 1 || self.msaa || mesh.is_some(), "{}x water visibility is not supported here", f.samples);
        let [w, h, d] = self.world;
        let top = f.view.visible_top(h) as u32;
        let ray = mesh.is_none();
        pipes.water_ready(gpu, f.samples, ray);
        self.ensure_targets(gpu, pipes, &f, &io, mesh.as_ref());
        let t = self.targets.as_ref().unwrap();

        // The quads, when the water, the slicer or the look changed.
        if self.stale || self.built != Some((top, f.look)) {
            let head: Vec<u8> = [0u32, 1, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
            gpu.queue.write_buffer(&self.quads, 0, &head);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water build"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipes.water.build.as_ref().unwrap());
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &self.build_group, &[]);
            pass.dispatch_workgroups(w.div_ceil(4), top.div_ceil(4), d.div_ceil(4));
            drop(pass);
            self.stale = false;
            self.built = Some((top, f.look));
        }

        // The raster.
        let vp = f.view.view_proj;
        let mut rc = Vec::with_capacity(80);
        for col in vp {
            for x in col {
                rc.extend_from_slice(&x.to_le_bytes());
            }
        }
        for x in [w as f32, top as f32, h as f32, d as f32] {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.raster_cam, 0, &rc);
        // The core's view depth of a world point: clip w (perspective), clip z times the reach
        // (parallel rays, whose view depth is t along the forward axis).
        let row = |r: usize| [vp[0][r], vp[1][r], vp[2][r], vp[3][r]];
        let parallel = vp[0][3] == 0.0 && vp[1][3] == 0.0 && vp[2][3] == 0.0;
        let depth_row = if parallel { row(2).map(|v| v * f.view.rays.reach) } else { row(3) };
        let block: Vec<u8> = depth_row
            .into_iter()
            .chain([f.s as f32, 0.0, 0.0, 0.0])
            .flat_map(|x| x.to_le_bytes())
            .collect();
        gpu.queue.write_buffer(&self.raster_k, 0, &block);
        let laps = self.laps(f.view, top);
        {
            let (depth_view, load) = match &mesh {
                Some(m) => (m.depth, wgpu::LoadOp::Load),
                None => (&t.depth.as_ref().unwrap().view, wgpu::LoadOp::Clear(0.0)),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water raster"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.vis.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipes.water.rasters[&(f.samples, ray)]);
            pass.set_bind_group(0, &self.raster_cam_group, &[]);
            pass.set_bind_group(2, &t.raster_group, &[]);
            for lap in laps {
                pass.set_bind_group(1, &self.laps_group, &[((lap + LAPS) as u64 * LAP_STRIDE) as u32]);
                pass.draw_indirect(&self.quads, 0);
            }
        }
        stamp(encoder, 0);

        // The shade, over copies of the core's images.
        let mut block: Vec<u8> = vp
            .iter()
            .flatten()
            .copied()
            .chain([if ray { 0.0 } else { 1.0 }, if f.sky_on { 1.0 } else { 0.0 }, if io.life_drawn { 1.0 } else { 0.0 }, 0.0])
            .flat_map(|x| x.to_le_bytes())
            .collect();
        for x in [t.rows.0, t.rows.1, 0, 0] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.shade_k, 0, &block);
        let extent = wgpu::Extent3d {
            width: f.size.0,
            height: f.size.1,
            depth_or_array_layers: 1,
        };
        let sources = [(io.final_, 0, 8), (io.life, 1, 8), (io.surface, 2, 16), (io.colour, 3, 8)];
        for (texture, i, bpp) in sources {
            if i == 1 && !io.life_drawn {
                continue;
            }
            let row = if bpp == 16 { t.rows.1 } else { t.rows.0 };
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &t.copies[i],
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row * bpp),
                        rows_per_image: Some(f.size.1),
                    },
                },
                extent,
            );
        }
        let head: Vec<u8> = [0u32, 1, 1, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&t.list, 0, &head);
        let ms = usize::from(f.samples > 1);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water shade"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipes.water.shades[ms].as_ref().unwrap());
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &t.shade_group, &[]);
            // `rcore_water_pass.wgsl`'s workgroup of 16 x 8.
            pass.dispatch_workgroups(f.size.0.div_ceil(16), f.size.1.div_ceil(8), 1);
        }
        stamp(encoder, 2);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water extra"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipes.water.extras[ms].as_ref().unwrap());
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &t.extra_group, &[]);
            pass.dispatch_workgroups_indirect(&t.list, 0);
        }
        stamp(encoder, 1);
        encoder.copy_buffer_to_buffer(&t.list, 0, &self.head_read, 0, 16);
        Ok(())
    }

    /// How many pixels the last frame's extra pass took (a read-back after the frame).
    pub(crate) fn listed(&self, gpu: &Gpu) -> Result<u32> {
        let slice = self.head_read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        let n = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("water extra count: {e:?}"))?;
            u32::from_le_bytes(bytes[12..16].try_into().unwrap())
        };
        self.head_read.unmap();
        Ok(n)
    }

    /// The quads the last build wrote and the buffer's room (a read-back: captures and tests).
    pub fn quads(&self, gpu: &Gpu) -> Result<(u32, u32)> {
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water quads count"),
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("water quads count");
        encoder.copy_buffer_to_buffer(&self.quads, 0, &read, 0, 16);
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(10)),
        })?;
        let n = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("water quads: {e:?}"))?;
            u32::from_le_bytes(bytes[0..4].try_into().unwrap()) / 6
        };
        read.unmap();
        let room = ((self.quads.size() - 16) / 8) as u32;
        Ok((n, room))
    }
}
