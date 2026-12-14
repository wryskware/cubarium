//! **TRI-WHY: what the fine models' entries are, counted** (a counted frame only).
//!
//! In game terms: of the plants, ground cover, buildings and animals drawn as fine models, how
//! many entries (an instance on one lap at one level) each kind draws at each level, how big
//! a voxel of that level and the whole entry are on the picture as rendered, and how many put
//! no pixel in the picture because nearer things hide them wholly.
//!
//! - **The list part**: a list built for a census job ([`super::Job::census`]) keeps one
//!   [`CensusEntry`] a drawn entry (its kind, level, faces, world centre, voxel and radius);
//!   no other list makes or holds any ([`super::FineLists::census`] is `None`).
//! - **The picture part**: the counted picture measures them against its own camera and
//!   drawn size ([`tally`]), and after the picture draws each entry again over its layer's
//!   finished depth into an id target (layer A at its four samples, the grown plants in the
//!   plant layer), each sample naming the entry whose own fragment made that depth; a compute
//!   pass counts each entry's samples ([`CensusGpu`]).
//!
//! **The hidden count's limits.** Layer A's depth is its own (cover, buildings, animals): its
//! fragments were already left out behind the core's surface and the plants (the occluder),
//! so an entry with no sample is hidden by the terrain, the plants or another layer-A model.
//! The grown plants are counted in the plant layer against the plants' depth and then the
//! core's surface (the terrain), not against layer A drawn over them later. Layer B (entries
//! mid-fade) is not measured ([`FineCensus::layer_b`]). LIVE's posed meshes are not entries.
//! A sample shared by two entries at exactly the same depth counts for each.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::super::super::Gpu;
use super::{Cands, CoreView, CoverLook, Draw, FineFrame, FinePlace, FinePush, Src, VoxelProjection, draw_direct, life};

/// The kinds counted, in [`FineCensus::kinds`]' order.
pub const KINDS: [&str; 5] = ["grown", "cover", "building", "animal", "other"];
pub(super) const GROWN: u8 = 0;
pub(super) const COVER: u8 = 1;
pub(super) const BUILDING: u8 = 2;
pub(super) const ANIMAL: u8 = 3;
pub(super) const OTHER: u8 = 4;

/// The levels counted (deeper levels count as the last).
pub const LEVELS: usize = 8;
/// One voxel of the entry's level on the picture as rendered, pixels: under 0.5, 0.5-1, 1-2,
/// 2-4, 4-8, 8 and over.
pub const VOXEL_PX: [f32; 5] = [0.5, 1.0, 2.0, 4.0, 8.0];
/// The entry's whole extent (its sphere's diameter) on the picture as rendered, pixels: under
/// 4, 4-8, 8-16, 16-32, 32-64, 64 and over.
pub const EXTENT_PX: [f32; 5] = [4.0, 8.0, 16.0, 32.0, 64.0];
/// The pixels an entry shows: 0, 1-4, 5-16, 17-64, over 64.
pub const SHOWN_PX: [u32; 4] = [0, 4, 16, 64];

/// Which bucket of `edges` (ascending) `v` falls in: below the first is 0, at or past the
/// last is `edges.len()`.
fn bucket(edges: &[f32], v: f32) -> usize {
    edges.iter().take_while(|&&e| v >= e).count()
}

/// The bucket of [`VOXEL_PX`] a voxel of `px` pixels falls in.
pub fn voxel_bucket(px: f32) -> usize {
    bucket(&VOXEL_PX, px)
}

/// The bucket of [`EXTENT_PX`] an extent of `px` pixels falls in.
pub fn extent_bucket(px: f32) -> usize {
    bucket(&EXTENT_PX, px)
}

/// The bucket of [`SHOWN_PX`] `px` shown pixels fall in (0 alone in the first).
pub fn shown_bucket(px: u32) -> usize {
    SHOWN_PX.iter().take_while(|&&e| px > e).count()
}

/// Samples to pixels: a pixel per `per_pixel` samples, any sample at least one.
pub fn shown_px(samples: u32, per_pixel: u32) -> u32 {
    samples.div_ceil(per_pixel.max(1))
}

/// **One drawn entry of a census list.**
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CensusEntry {
    /// Its kind ([`KINDS`]), level, its model's levels, its layer (0 A, 1 B, 2 the plant layer).
    pub(super) kind: u8,
    pub(super) level: u8,
    pub(super) levels: u8,
    pub(super) layer: u8,
    pub(super) model: u32,
    /// The instance number its draws give it (the census targets' id, less one).
    pub(super) row: u32,
    /// Faces submitted (FINE-DIRS: of the directions it can show), and its level's whole (in
    /// the draw's unit: a merged quad counts as one, as it is drawn).
    pub(super) faces: u32,
    pub(super) whole: u32,
    /// Its model's sphere in the world (centre, radius) and its level's and its model's
    /// coarsest level's voxel edge, world voxels.
    pub(super) centre: [f32; 3],
    pub(super) radius: f32,
    pub(super) voxel: f32,
    pub(super) coarsest: f32,
}

/// The kind an instance standing at `place` counts as.
fn kind_of(place: &FinePlace) -> u8 {
    match place {
        FinePlace::Grown { .. } => GROWN,
        FinePlace::Meadow { .. } => COVER,
        FinePlace::Building { .. } => BUILDING,
        FinePlace::Figure { .. } | FinePlace::Posed { .. } => ANIMAL,
        FinePlace::Plant { .. } | FinePlace::Free { .. } => OTHER,
    }
}

/// **A walked list's census** (a census job's alone): each entry `draws` name (their
/// `first` counting `order`'s places, the rows `row_base` on), with the faces they submit for
/// it, its kind (a grown plant's or a cover brick's by its source, any other by the kind of
/// the first instance of its model in `look`), level and its model's sphere and voxels in the
/// world (its entry's axes' scale).
pub(super) fn census_of(draws: &[Draw], order: &[(u64, u32)], keyed: &Cands, look: &CoverLook<'_>, row_base: u32) -> CensusList {
    let mut kinds = vec![OTHER; look.models.len()];
    let mut seen = vec![false; look.models.len()];
    for inst in look.instances {
        if let Some(s) = seen.get_mut(inst.model).filter(|s| !**s) {
            *s = true;
            kinds[inst.model] = kind_of(&inst.place);
        }
    }
    // Each entry's faces and its level's whole, and its layer, from the draws that name it.
    let mut drawn: Vec<Option<(u32, u32, u8)>> = vec![None; order.len()];
    for d in draws {
        let layer = if d.plant { 2 } else { u8::from(d.b) };
        for i in d.first..d.first + d.count {
            if let Some(slot) = drawn.get_mut(i as usize) {
                let faces = slot.map_or(0, |s| s.0) + d.faces;
                *slot = Some((faces, d.spans[6], layer));
            }
        }
    }
    let mut entries = Vec::with_capacity(drawn.iter().flatten().count());
    for (i, (&(key, c), slot)) in order.iter().zip(&drawn).enumerate() {
        let Some((faces, whole, layer)) = *slot else { continue };
        let (model, level, _) = Cands::unpack(key);
        let Some(m) = look.models.get(model) else { continue };
        let Some(lv) = m.levels.get(usize::from(level)) else { continue };
        let kind = match keyed.src[c as usize] {
            Src::Grown { .. } => GROWN,
            Src::Cover { .. } => COVER,
            Src::Entry(_) => kinds[model],
        };
        let e = keyed.entry_at(c, look);
        let axes = [e.ax, e.ay, e.az];
        let scale = (axes[0][0] * axes[0][0] + axes[0][1] * axes[0][1] + axes[0][2] * axes[0][2]).sqrt();
        let centre = [0, 1, 2].map(|k| e.pos[k] + axes[0][k] * m.centre[0] + axes[1][k] * m.centre[1] + axes[2][k] * m.centre[2]);
        let coarsest = m.levels.last().map_or(lv.size, |l| l.size);
        entries.push(CensusEntry {
            kind, level, levels: m.levels.len().min(255) as u8, layer, model: model as u32, row: row_base + i as u32, faces, whole,
            centre, radius: m.radius * scale, voxel: lv.size * scale, coarsest: coarsest * scale,
        });
    }
    CensusList { entries, whole: true }
}

/// **A list's census**: its entries, and whether the static list's are among them (a merged
/// list whose static part was built without a census has the dynamic part's alone).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CensusList {
    pub(super) entries: Vec<CensusEntry>,
    pub(super) whole: bool,
}

/// **One kind's counts** in a counted frame ([`FineCensus`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CensusKind {
    /// Its models among the entries, the fewest and most levels they have, and their
    /// coarsest levels' voxel edge (world voxels), least and most.
    pub models: u32,
    pub levels_min: u32,
    pub levels_max: u32,
    pub coarsest_min: f32,
    pub coarsest_max: f32,
    /// By level: entries, faces submitted, faces of the whole level.
    pub entries: [u32; LEVELS],
    pub faces: [u64; LEVELS],
    pub faces_whole: [u64; LEVELS],
    /// Entries and their faces by one voxel's drawn pixels ([`VOXEL_PX`]); those at their
    /// model's coarsest level alone too.
    pub entries_by_voxel_px: [u32; 6],
    pub faces_by_voxel_px: [u64; 6],
    pub coarsest_by_voxel_px: [u32; 6],
    /// Entries and their faces by the whole entry's drawn pixels ([`EXTENT_PX`]).
    pub entries_by_extent_px: [u32; 6],
    pub faces_by_extent_px: [u64; 6],
    /// Of the entries whose layer was measured: how many, how many put no pixel in it (and
    /// their faces), and all of them by the pixels they show ([`SHOWN_PX`]).
    pub measured: u32,
    pub hidden: u32,
    pub hidden_faces: u64,
    pub by_shown_px: [u32; 5],
}

/// **TRI-WHY: a counted frame's fine entries by kind, level and size** ([`KINDS`]' order).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineCensus {
    pub kinds: [CensusKind; 5],
    /// The static list (plants, cover, buildings) was counted, not the animals' alone.
    pub whole: bool,
    /// Whether the hidden entries were measured (layer A, the plant layer), and the entries in
    /// layer B (mid-fade, never measured).
    pub measured_a: bool,
    pub measured_plants: bool,
    pub layer_b: u32,
    /// The picture size the pixels are of (as rendered, before any upscale).
    pub size: (u32, u32),
}

/// **The census of `entries` for a picture of `size` from `view`**, with each entry's shown
/// samples by row (`shown`, those of the layers measured: `measured[layer]`, `per_pixel`
/// samples a pixel in each layer) when the hidden pass ran.
pub(super) fn tally(list: &CensusList, view: &CoreView, size: (u32, u32), shown: Option<(&[u32], [bool; 3], [u32; 3])>) -> FineCensus {
    let projection = VoxelProjection::new(view, size);
    let mut out = FineCensus { whole: list.whole, size, ..FineCensus::default() };
    if let Some((_, measured, _)) = shown {
        out.measured_a = measured[0];
        out.measured_plants = measured[2];
    }
    let mut models: Vec<(u8, u32, u8, f32)> = Vec::new();
    for e in &list.entries {
        let k = &mut out.kinds[usize::from(e.kind.min(4))];
        let level = usize::from(e.level).min(LEVELS - 1);
        let (faces, whole) = (u64::from(e.faces), u64::from(e.whole));
        k.entries[level] += 1;
        k.faces[level] += faces;
        k.faces_whole[level] += whole;
        let px = projection.at(e.centre);
        let v = voxel_bucket(px * e.voxel);
        k.entries_by_voxel_px[v] += 1;
        k.faces_by_voxel_px[v] += faces;
        if e.level + 1 >= e.levels {
            k.coarsest_by_voxel_px[v] += 1;
        }
        let x = extent_bucket(px * 2.0 * e.radius);
        k.entries_by_extent_px[x] += 1;
        k.faces_by_extent_px[x] += faces;
        models.push((e.kind.min(4), e.model, e.levels, e.coarsest));
        if e.layer == 1 {
            out.layer_b += 1;
        }
        if let Some((samples, measured, per_pixel)) = shown {
            let layer = usize::from(e.layer.min(2));
            if measured[layer] {
                let px = shown_px(samples.get(e.row as usize).copied().unwrap_or(0), per_pixel[layer]);
                k.measured += 1;
                k.by_shown_px[shown_bucket(px)] += 1;
                if px == 0 {
                    k.hidden += 1;
                    k.hidden_faces += faces;
                }
            }
        }
    }
    models.sort_by_key(|m| (m.0, m.1));
    models.dedup_by_key(|m| (m.0, m.1));
    for (kind, _, levels, coarsest) in models {
        let k = &mut out.kinds[usize::from(kind)];
        let levels = u32::from(levels);
        if k.models == 0 {
            (k.levels_min, k.levels_max, k.coarsest_min, k.coarsest_max) = (levels, levels, coarsest, coarsest);
        } else {
            k.levels_min = k.levels_min.min(levels);
            k.levels_max = k.levels_max.max(levels);
            k.coarsest_min = k.coarsest_min.min(coarsest);
            k.coarsest_max = k.coarsest_max.max(coarsest);
        }
        k.models += 1;
    }
    out
}

/// **A picture's census on the device**: the pipelines, each entry's shown samples by row,
/// and what was measured (set as the passes are recorded).
pub(super) struct CensusGpu {
    pipes: Arc<CensusPipes>,
    pub(super) shown: wgpu::Buffer,
    pub(super) rows: u32,
    /// Bit 0: layer A measured; bit 2: the plant layer.
    pub(super) measured: AtomicU32,
    /// The plant layer's samples a pixel (layer A's are [`life::FIG_SAMPLES`]).
    pub(super) plant_samples: AtomicU32,
}

impl CensusGpu {
    pub(super) fn new(gpu: &Gpu, pipes: Arc<CensusPipes>, rows: u32) -> CensusGpu {
        let shown = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine census shown"),
            size: u64::from(rows.max(1)) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        CensusGpu { pipes, shown, rows: rows.max(1), measured: AtomicU32::new(0), plant_samples: AtomicU32::new(1) }
    }

    /// What was measured (A, B, the plant layer) and each layer's samples a pixel.
    pub(super) fn layers(&self) -> ([bool; 3], [u32; 3]) {
        let m = self.measured.load(Ordering::Acquire);
        ([m & 1 != 0, false, m & 4 != 0], [life::FIG_SAMPLES, life::FIG_SAMPLES, self.plant_samples.load(Ordering::Acquire)])
    }
}

/// **The census's pipelines**, made the first time a census is asked (never for a picture
/// that is not counted).
pub(super) struct CensusPipes {
    a: wgpu::RenderPipeline,
    plant: wgpu::RenderPipeline,
    tally_ms: wgpu::ComputePipeline,
    tally: wgpu::ComputePipeline,
}

/// What the census pipelines are made from (the fine pass's module and layouts).
#[derive(Clone)]
pub(super) struct CensusSource {
    pub(super) world_layout: wgpu::BindGroupLayout,
    pub(super) data_layout: wgpu::BindGroupLayout,
    pub(super) module: wgpu::ShaderModule,
    pub(super) constants: Vec<(String, f64)>,
}

const TALLY: &str = r"
@group(0) @binding(0) var<storage, read_write> shown: array<atomic<u32>>;
@group(0) @binding(1) var idsMs: texture_multisampled_2d<u32>;
@group(0) @binding(2) var ids: texture_2d<u32>;

fn countId(id: u32) {
    if (id != 0u && id - 1u < arrayLength(&shown)) { atomicAdd(&shown[id - 1u], 1u); }
}

@compute @workgroup_size(8, 8)
fn tallyMs(@builtin(global_invocation_id) g: vec3<u32>) {
    if (any(g.xy >= textureDimensions(idsMs))) { return; }
    for (var s = 0u; s < textureNumSamples(idsMs); s++) {
        countId(textureLoad(idsMs, vec2<i32>(g.xy), i32(s)).x);
    }
}

@compute @workgroup_size(8, 8)
fn tally(@builtin(global_invocation_id) g: vec3<u32>) {
    if (any(g.xy >= textureDimensions(ids))) { return; }
    countId(textureLoad(ids, vec2<i32>(g.xy), 0).x);
}
";

impl CensusPipes {
    pub(super) fn build(gpu: &Gpu, src: &CensusSource) -> anyhow::Result<CensusPipes> {
        gpu.validated("core fine census", || {
            let cam_layout = life::cam_layout(gpu);
            let images_layout = life::figure_images_layout(gpu);
            let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("core fine census"),
                bind_group_layouts: &[Some(&src.world_layout), Some(&src.data_layout), Some(&cam_layout), Some(&images_layout)],
                immediate_size: 32,
            });
            let constants: Vec<(&str, f64)> = src.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let render = |label: &str, vs: &str, fs: &str, samples: u32| {
                crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &src.module,
                        entry_point: Some(vs),
                        compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &src.module,
                        entry_point: Some(fs),
                        compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                        targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    }),
                    primitive: Default::default(),
                    // Over the layer's finished depth: a sample its own fragment made passes.
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                    multiview_mask: None,
                    cache: None,
                })
            };
            let a = render("core fine census A", "rcFineCensusVert", "rcFineCensusFrag", life::FIG_SAMPLES);
            let plant = render("core fine census plants", "rcFinePlantCensusVert", "rcFinePlantCensusFrag", 1);
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine census tally"),
                source: wgpu::ShaderSource::Wgsl(TALLY.into()),
            });
            let compute = |entry: &str| crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some("core fine census tally"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            Ok(CensusPipes { a, plant, tally_ms: compute("tallyMs"), tally: compute("tally") })
        })
    }
}

/// An id target the size and samples of `depth`'s texture.
fn ids_like(gpu: &Gpu, depth: &wgpu::TextureView) -> wgpu::Texture {
    let t = depth.texture();
    gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some("core fine census ids"),
        size: t.size(),
        mip_level_count: 1,
        sample_count: t.sample_count(),
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Uint,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// The groups the census draws bind (as the layer's own draws do).
pub(crate) struct CensusBinds<'a> {
    pub(crate) world: &'a wgpu::BindGroup,
    pub(crate) cam: &'a wgpu::BindGroup,
    pub(crate) images: &'a wgpu::BindGroup,
}

impl FineFrame {
    /// **TRI-WHY: layer A's entries counted** over its finished `depth` (the layer's texel
    /// (0, 0) is screen pixel `origin`, as [`FineFrame::draw`] draws it); nothing without a
    /// census.
    pub(crate) fn census_layer_a(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, origin: (u32, u32),
        screen: (u32, u32), before: u32, binds: &CensusBinds<'_>) {
        let Some(c) = &self.census else { return };
        let draws: Vec<&Draw> = self.draws.iter().filter(|d| !d.b && !d.plant).collect();
        let ids = ids_like(gpu, depth);
        let view = ids.create_view(&Default::default());
        {
            let mut pass = self.census_pass(encoder, &view, depth, "core fine census A");
            pass.set_viewport(-(origin.0 as f32), -(origin.1 as f32), screen.0 as f32, screen.1 as f32, 0.0, 1.0);
            pass.set_pipeline(&c.pipes.a);
            self.census_binds(&mut pass, binds);
            for d in draws {
                let push = FinePush { k: [d.first_face as i32, before as i32, d.skin, i32::from(self.quads.is_some())], origin: self.push_origin(origin) };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                draw_direct(&mut pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
            }
        }
        c.tally(gpu, encoder, &view, true);
        c.measured.fetch_or(1, Ordering::AcqRel);
    }

    /// **TRI-WHY: the grown plants counted** over the plant layer's finished `depth` (`aa`
    /// samples a picture pixel along each axis), then the core's surface (`binds.images`
    /// naming the core's depth).
    pub(crate) fn census_plants(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, aa: u32, binds: &CensusBinds<'_>) {
        let Some(c) = &self.census else { return };
        let ids = ids_like(gpu, depth);
        let view = ids.create_view(&Default::default());
        {
            let mut pass = self.census_pass(encoder, &view, depth, "core fine census plants");
            pass.set_pipeline(&c.pipes.plant);
            self.census_binds(&mut pass, binds);
            for d in self.draws.iter().filter(|d| d.plant) {
                let push = FinePush { k: [d.first_face as i32, 0, -1, i32::from(self.quads.is_some())], origin: [aa as i32, 0, 0, 0] };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                draw_direct(&mut pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
            }
        }
        c.tally(gpu, encoder, &view, false);
        c.plant_samples.store(aa * aa, Ordering::Release);
        c.measured.fetch_or(4, Ordering::AcqRel);
    }

    fn census_pass<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, ids: &wgpu::TextureView, depth: &wgpu::TextureView, label: &str) -> wgpu::RenderPass<'e> {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: ids,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    fn census_binds(&self, pass: &mut wgpu::RenderPass<'_>, binds: &CensusBinds<'_>) {
        pass.set_bind_group(0, binds.world, &[0]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(2, binds.cam, &[]);
        pass.set_bind_group(3, binds.images, &[]);
        if let Some(q) = &self.quads {
            pass.set_index_buffer(q.slice(..), wgpu::IndexFormat::Uint32);
        }
    }
}

impl CensusGpu {
    /// Each sample of `ids` added to its entry's count.
    fn tally(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ids: &wgpu::TextureView, multisampled: bool) {
        let pipeline = if multisampled { &self.pipes.tally_ms } else { &self.pipes.tally };
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("core fine census tally"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.shown.as_entire_binding() },
                wgpu::BindGroupEntry { binding: if multisampled { 1 } else { 2 }, resource: wgpu::BindingResource::TextureView(ids) },
            ],
        });
        let size = ids.texture().size();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core fine census tally"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    /// An entry of `kind` at level `level` of `levels`, its voxel `voxel` and radius `radius`
    /// (world voxels), `faces` of `whole` submitted, at `centre`, in layer A as row `row`.
    fn entry(kind: u8, level: u8, levels: u8, voxel: f32, radius: f32, faces: u32, row: u32) -> CensusEntry {
        CensusEntry {
            kind, level, levels, layer: 0, model: u32::from(kind) * 10 + u32::from(levels), row, faces, whole: 2 * faces,
            centre: [20.0, 2.0, 12.0], radius, voxel, coarsest: 0.25 * f32::from(1u8 << (levels - 1)),
        }
    }

    /// A parallel camera 50 voxels tall over a 200 x 100 picture: two pixels a world voxel
    /// everywhere in view, whatever the depth.
    fn two_px() -> (CoreView, (u32, u32)) {
        let size = (200, 100);
        (CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 40.0, 50.0).view(size), size)
    }

    #[test]
    fn the_buckets_take_their_lower_edge_and_leave_their_upper() {
        assert_eq!([0.0, 0.49, 0.5, 0.99, 1.0, 3.99, 4.0, 7.99, 8.0, 100.0].map(voxel_bucket), [0, 0, 1, 1, 2, 3, 4, 4, 5, 5]);
        assert_eq!([0.0, 3.9, 4.0, 8.0, 16.0, 31.9, 32.0, 64.0, 1e6].map(extent_bucket), [0, 0, 1, 2, 3, 3, 4, 5, 5]);
        assert_eq!([0, 1, 4, 5, 16, 17, 64, 65].map(shown_bucket), [0, 1, 1, 2, 2, 3, 3, 4]);
        // Four samples a pixel: three samples are one pixel, 65 are 17.
        assert_eq!([0, 1, 3, 4, 5, 64, 65].map(|s| shown_px(s, 4)), [0, 1, 1, 1, 2, 16, 17]);
    }

    /// **Hand-worked**: at two pixels a voxel, voxels of 0.2, 0.4, 0.75, 1.5, 3 and 5 world
    /// voxels span 0.4, 0.8, 1.5, 3, 6 and 10 pixels (one a bucket), and radii of 0.5, 1.5,
    /// 3, 6, 12 and 20 make extents of 2, 6, 12, 24, 48 and 80 pixels (one a bucket).
    #[test]
    fn a_hand_worked_frame_falls_one_entry_a_bucket() {
        let (view, size) = two_px();
        assert!((VoxelProjection::new(&view, size).at([20.0, 2.0, 12.0]) - 2.0).abs() < 1e-3, "the fixture's scale");
        let voxels = [0.2, 0.4, 0.75, 1.5, 3.0, 5.0];
        let radii = [0.5, 1.5, 3.0, 6.0, 12.0, 20.0];
        let entries: Vec<CensusEntry> = (0..6).map(|i| {
            // Kind cover, levels 0..5 of a six-level model (the last its coarsest).
            entry(COVER, i as u8, 6, voxels[i], radii[5 - i], 10 * (i as u32 + 1), i as u32)
        }).collect();
        let c = tally(&CensusList { entries, whole: true }, &view, size, None);
        let k = &c.kinds[usize::from(COVER)];
        assert_eq!(k.entries_by_voxel_px, [1; 6]);
        assert_eq!(k.entries_by_extent_px, [1; 6]);
        // Faces 10..60 by level; the voxel buckets hold the same order, the extent buckets the
        // reverse (the largest radius went to level 0).
        assert_eq!(k.faces_by_voxel_px, [10, 20, 30, 40, 50, 60]);
        assert_eq!(k.faces_by_extent_px, [60, 50, 40, 30, 20, 10]);
        assert_eq!(&k.entries[..6], &[1; 6]);
        assert_eq!(&k.faces_whole[..6], &[20, 40, 60, 80, 100, 120]);
        // Only level 5 is its model's coarsest: its voxel spans 10 pixels.
        assert_eq!(k.coarsest_by_voxel_px, [0, 0, 0, 0, 0, 1]);
        assert_eq!((k.models, k.levels_min, k.levels_max, k.coarsest_min), (1, 6, 6, 8.0));
        assert_eq!((k.measured, k.hidden), (0, 0), "nothing measured without the hidden pass");
        assert!(c.whole);
    }

    /// Shown samples by row: a row with none is hidden (its faces counted), the rest fall by
    /// their pixels; entries of an unmeasured layer (B) are neither.
    #[test]
    fn hidden_entries_are_those_with_no_sample_in_a_measured_layer() {
        let (view, size) = two_px();
        let mut entries = vec![
            entry(BUILDING, 0, 2, 0.5, 2.0, 100, 0),
            entry(BUILDING, 0, 2, 0.5, 2.0, 200, 1),
            entry(BUILDING, 1, 2, 1.0, 2.0, 300, 2),
            entry(GROWN, 0, 3, 0.25, 4.0, 50, 3),
        ];
        entries[3].layer = 2;
        let mut b = entry(BUILDING, 1, 2, 1.0, 2.0, 400, 4);
        b.layer = 1;
        entries.push(b);
        // Rows 0..4: 0 samples, 3 (one pixel at four), 300 (75 pixels), 9 (plant layer at one
        // sample a pixel: 9 pixels), 0 (layer B: not read).
        let shown = [0, 3, 300, 9, 0];
        let c = tally(&CensusList { entries, whole: false }, &view, size, Some((&shown, [true, false, true], [4, 4, 1])));
        let b = &c.kinds[usize::from(BUILDING)];
        assert_eq!((b.measured, b.hidden, b.hidden_faces), (3, 1, 100));
        assert_eq!(b.by_shown_px, [1, 1, 0, 0, 1]);
        let g = &c.kinds[usize::from(GROWN)];
        assert_eq!((g.measured, g.hidden, g.by_shown_px), (1, 0, [0, 0, 1, 0, 0]));
        assert_eq!(c.layer_b, 1);
        assert!(c.measured_a && c.measured_plants && !c.whole);
        // One building model of two levels (kind * 10 + levels names the model here).
        assert_eq!((b.models, b.levels_min, b.levels_max), (1, 2, 2));
    }
}
