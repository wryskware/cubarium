//! **The derived planes from lists** (render-feed plan §4.4; the stage 1 plan's §4.4 items 1–3).
//!
//! - **The brick hierarchy** ([`WorldFeed::record_hierarchy`]): `rcore_bricks.wgsl`'s
//!   `level1_list` and `level2_list` rebuild the 4³ and 16³ blocks of the 8³ bricks the last
//!   [`WorldFeed::record_compose`] wrote, from the volume, with the same `bits` rule as the
//!   whole build. No region table and no cap: a compose's list of any length is one indirect
//!   dispatch. `whole` takes every brick instead (a resync).
//! - **The roof** ([`WorldFeed::record_roof`], `rcore_roof.wgsl`): the scatter marks the bricks
//!   a material record touched in a third dirty set (whole material slices mark theirs too);
//!   the roof kernel takes and clears that set and walks every cell column under a marked
//!   brick top down from the terrain lane, writing `roof_table`'s gap into the `R8Uint` roof
//!   texture by a storage write. It reads the lanes, not the volume, so it does not wait on
//!   the compose's budget.
//! - **The water surfaces and the sky-cut** ([`WorldFeed::take_columns`]): the cell columns of
//!   the material and water records staged since the last take, on the CPU, as one-row
//!   [`TileBox`] runs for `WaterLayer::mark_tiles` and the sky-cut. A whole slice makes its
//!   kinds [`Columns::All`]. With them, the material records' [`SkyBoxes`]: the same columns with
//!   the highest row a record landed on, for the resident sky's dig cones
//!   ([`super::SkyResident::bake_columns`]).
#![forbid(unsafe_code)]

use anyhow::{Result, bail, ensure};

use super::super::Gpu;
use super::super::render_core::TileBox;
use super::super::upload::Upload;
use super::{READ_TIMEOUT, WorldFeed};
use crate::voxel::brick_dims;

pub(crate) const ROOF_SOURCE: &str = include_str!("../../../shaders/rcore_roof.wgsl");

/// What the roof texture needs for [`WorldFeed::record_roof`] to write it.
pub const ROOF_USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING);

/// Whether this device writes `R8Uint` storage textures (an adapter-specific format feature,
/// not WebGPU's). Without it [`WorldFeed::record_roof`] refuses and the roof stays on the
/// CPU path.
pub fn roof_storage_ok(gpu: &Gpu) -> bool {
    let f = gpu.adapter.get_texture_format_features(wgpu::TextureFormat::R8Uint);
    gpu.device.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        && f.allowed_usages.contains(wgpu::TextureUsages::STORAGE_BINDING)
        && f.flags.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
}

/// Cell columns of one kind of change: the listed boxes, or every column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Columns {
    /// One box a run of columns along x in one z row, ascending by `(z, x)`.
    Listed(Vec<TileBox>),
    /// Every column (a whole slice).
    All,
}

impl Default for Columns {
    fn default() -> Self {
        Columns::Listed(Vec::new())
    }
}

/// Columns `x` (round the ring: `x.end` may pass the width) by `z` (`z.end` may pass the depth
/// on a torus) in which material records landed, and the highest and lowest rows any of them
/// landed on: the plane cells whose sky they can change lie at or under `top`, in the fan's
/// cone over the box, and only those in the box or with a ray through its rows `lo..=top`
/// ([`super::SkyResident::bake_region`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkyBox {
    pub x: std::ops::Range<u32>,
    pub z: std::ops::Range<u32>,
    pub top: u32,
    pub lo: u32,
}

/// The sky's boxes of one take: listed (one a run of columns along x in one z row, ascending
/// by `(z, x)`), or every column (a whole material slice: a whole bake).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkyBoxes {
    Listed(Vec<SkyBox>),
    All,
}

impl Default for SkyBoxes {
    fn default() -> Self {
        SkyBoxes::Listed(Vec::new())
    }
}

/// The columns changed since the last [`WorldFeed::take_columns`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedColumns {
    /// Under water and material records: where the water surfaces may have moved
    /// (`WaterLayer::mark_tiles`; [`Columns::All`] is `mark_stale`).
    pub water: Columns,
    /// Under material records: where the terrain moved (the sky-cut's boxes).
    pub material: Columns,
    /// The material records' columns with their highest row: the resident sky's re-bakes.
    pub sky: SkyBoxes,
}

/// The columns noted between takes, as `z·w + x`.
#[derive(Default)]
pub(super) struct ColumnLog {
    water: Vec<u32>,
    material: Vec<u32>,
    /// The material records' `(z·w + x) << 32 | y`; squashed, each column's lowest and highest.
    sky: Vec<u64>,
    water_all: bool,
    material_all: bool,
}

/// Columns kept before the log sorts and dedups itself.
const COLUMN_SLACK: usize = 1 << 20;

fn squash(cols: &mut Vec<u32>) {
    cols.sort_unstable();
    cols.dedup();
}

/// Sorted, each column's lowest and highest rows alone (one entry when they are one).
fn squash_sky(cols: &mut Vec<u64>) {
    cols.sort_unstable();
    cols.dedup();
    let mut out = 0;
    for i in 0..cols.len() {
        let first = i == 0 || cols[i - 1] >> 32 != cols[i] >> 32;
        let last = i + 1 == cols.len() || cols[i + 1] >> 32 != cols[i] >> 32;
        if first || last {
            cols[out] = cols[i];
            out += 1;
        }
    }
    cols.truncate(out);
}

impl ColumnLog {
    pub(super) fn note(&mut self, (w, h, _): (u32, u32, u32), material: &[u32], water: &[u32]) {
        let col = |&c: &u32| c / (w * h) * w + c % w;
        if !self.material_all {
            self.material.extend(material.iter().map(col));
            if self.material.len() > COLUMN_SLACK {
                squash(&mut self.material);
            }
            self.sky.extend(material.iter().map(|c| u64::from(col(c)) << 32 | u64::from(c / w % h)));
            if self.sky.len() > COLUMN_SLACK {
                squash_sky(&mut self.sky);
            }
        }
        if !self.water_all {
            self.water.extend(material.iter().chain(water).map(col));
            if self.water.len() > COLUMN_SLACK {
                squash(&mut self.water);
            }
        }
    }

    /// Anything noted since the last take.
    pub(super) fn pending(&self) -> bool {
        self.water_all || self.material_all || !self.water.is_empty() || !self.material.is_empty() || !self.sky.is_empty()
    }

    pub(super) fn all(&mut self, material: bool, water: bool) {
        if material {
            self.material_all = true;
            self.material = Vec::new();
            self.sky = Vec::new();
        }
        if water {
            self.water_all = true;
            self.water = Vec::new();
        }
    }

    fn take(&mut self, w: u32) -> FeedColumns {
        let one = |all: &mut bool, cols: &mut Vec<u32>| {
            if std::mem::take(all) {
                cols.clear();
                return Columns::All;
            }
            squash(cols);
            let mut boxes: Vec<TileBox> = Vec::new();
            for &c in cols.iter() {
                let (x, z) = (c % w, c / w);
                match boxes.last_mut() {
                    Some(b) if b.z.start == z && b.x.end == x => b.x.end = x + 1,
                    _ => boxes.push(TileBox { x: x..x + 1, z: z..z + 1 }),
                }
            }
            cols.clear();
            Columns::Listed(boxes)
        };
        let sky = if self.material_all {
            self.sky.clear();
            SkyBoxes::All
        } else {
            squash_sky(&mut self.sky);
            let mut boxes: Vec<SkyBox> = Vec::new();
            for &e in &self.sky {
                let (c, y) = ((e >> 32) as u32, e as u32);
                let (x, z) = (c % w, c / w);
                match boxes.last_mut() {
                    // The same column again (its highest row), or the next one along x.
                    Some(b) if b.z.start == z && b.x.end == x + 1 => {
                        b.top = b.top.max(y);
                        b.lo = b.lo.min(y);
                    }
                    Some(b) if b.z.start == z && b.x.end == x => {
                        b.x.end = x + 1;
                        b.top = b.top.max(y);
                        b.lo = b.lo.min(y);
                    }
                    _ => boxes.push(SkyBox { x: x..x + 1, z: z..z + 1, top: y, lo: y }),
                }
            }
            self.sky.clear();
            SkyBoxes::Listed(boxes)
        };
        let water = one(&mut self.water_all, &mut self.water);
        let material = one(&mut self.material_all, &mut self.material);
        FeedColumns { water, material, sky }
    }
}

/// The hierarchy's and the roof's pipelines and params, held by [`WorldFeed`].
pub(super) struct Deriver {
    build1: wgpu::BindGroupLayout,
    build2: wgpu::BindGroupLayout,
    list_layout: wgpu::BindGroupLayout,
    level1_list: wgpu::ComputePipeline,
    level2_list: wgpu::ComputePipeline,
    list_params: wgpu::Buffer,
    roof_layout: wgpu::BindGroupLayout,
    /// `None` where the device lacks `R8Uint` storage ([`roof_storage_ok`]).
    roof: Option<wgpu::ComputePipeline>,
    roof_params: wgpu::Buffer,
    /// The hierarchy's and the roof's bind groups, kept while what they bind is the same
    /// (behind a lock: both record through `&WorldFeed`).
    groups: std::sync::Mutex<DeriveGroups>,
}

/// PRESENTER-QUIET: the derived planes' bind groups, each with the resources it binds that the
/// [`Deriver`] does not own for life (its `list_params` and `roof_params` are made once in
/// [`Deriver::new`] and never replaced). A group is rebuilt when any keyed resource is another
/// one, never left pointing at a replaced one.
#[derive(Default)]
struct DeriveGroups {
    /// "feed bricks" ×2: (volume → `l1`) and (`l1` → `l2`).
    levels: Option<(LevelsKey, [wgpu::BindGroup; 2])>,
    /// "feed bricks list": the compose's own list (0) and any other caller's list (1), so a
    /// frame that runs both keeps both.
    lists: [Option<(wgpu::Buffer, wgpu::BindGroup)>; 2],
    /// "feed roof": the terrain lane, the dirty sets and the roof texture.
    roof: Option<([wgpu::Buffer; 2], wgpu::Texture, wgpu::BindGroup)>,
}

#[derive(PartialEq)]
struct LevelsKey {
    volume: wgpu::Texture,
    l1: wgpu::TextureView,
    l2: wgpu::TextureView,
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None }
}

fn buf(ty: wgpu::BufferBindingType) -> wgpu::BindingType {
    wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None }
}

fn sampled_3d() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Uint,
        view_dimension: wgpu::TextureViewDimension::D3,
        multisampled: false,
    }
}

fn storage_3d(format: wgpu::TextureFormat) -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: wgpu::TextureViewDimension::D3,
    }
}

impl Deriver {
    pub(super) fn new(gpu: &Gpu) -> Result<Deriver> {
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let r32 = wgpu::TextureFormat::R32Uint;
        // `rcore_bricks.wgsl`'s groups 0 and 1, as the render core binds them.
        let rgba = super::super::render_core::BRICK1_FORMAT;
        let build1 = layout("feed bricks 1", &[entry(0, sampled_3d()), entry(1, storage_3d(rgba))]);
        let build2 = layout("feed bricks 2", &[entry(0, sampled_3d()), entry(1, storage_3d(r32))]);
        let list_layout = layout(
            "feed bricks list",
            &[entry(0, buf(wgpu::BufferBindingType::Storage { read_only: true })), entry(1, buf(wgpu::BufferBindingType::Uniform))],
        );
        let roof_layout = layout(
            "feed roof",
            &[
                entry(0, buf(wgpu::BufferBindingType::Uniform)),
                entry(1, buf(wgpu::BufferBindingType::Storage { read_only: true })),
                entry(2, buf(wgpu::BufferBindingType::Storage { read_only: false })),
                entry(3, storage_3d(wgpu::TextureFormat::R8Uint)),
            ],
        );
        let pipeline = |module: &wgpu::ShaderModule, name: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: gpu.disk_pipeline_cache(),
            })
        };
        let module = |label, source: &str| {
            gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            })
        };
        let bricks = module("feed bricks", super::super::render_core::BRICKS);
        let level1_list = pipeline(&bricks, "level1_list", &[Some(&build1), None, None, Some(&list_layout)]);
        let level2_list = pipeline(&bricks, "level2_list", &[None, Some(&build2), None, Some(&list_layout)]);
        let roof = roof_storage_ok(gpu).then(|| pipeline(&module("feed roof", ROOF_SOURCE), "roof_columns", &[Some(&roof_layout)]));
        let uniform = |label, size| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        Ok(Deriver {
            build1,
            build2,
            list_layout,
            level1_list,
            level2_list,
            list_params: uniform("feed bricks list params", 16),
            roof_layout,
            roof,
            roof_params: uniform("feed roof params", 32),
            groups: Default::default(),
        })
    }
}

fn view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&Default::default())
}

impl WorldFeed {
    /// **The brick hierarchy from the list** (§4.4): the 4³ (`l1`, RGBA32Uint) and 16³ (`l2`, R32Uint) blocks of
    /// the 8³ bricks the last [`Self::record_compose`] wrote are rebuilt from `volume`, with
    /// `rcore_bricks.wgsl`'s `bits` (the render core's `bricks()` views). Record it after the
    /// compose. `whole` rebuilds every block instead (a resync).
    pub fn record_hierarchy(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        volume: &wgpu::Texture,
        (l1, l2): (&wgpu::TextureView, &wgpu::TextureView),
        whole: bool,
    ) -> Result<()> {
        self.hierarchy_list(gpu, encoder, upload, volume, (l1,l2), whole, self.composed(), None)
    }

    pub(crate) fn hierarchy_list(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>, volume: &wgpu::Texture,
        (l1,l2): (&wgpu::TextureView, &wgpu::TextureView), whole: bool,
        work: &wgpu::Buffer, count: Option<u32>) -> Result<()> {
        let (w, h, d) = self.dims;
        ensure!(
            (volume.width(), volume.height(), volume.depth_or_array_layers()) == (w, h, d)
                && volume.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING),
            "the volume is not this world's {w}x{h}x{d} with TEXTURE_BINDING"
        );
        let dv = &self.deriver;
        upload.bytes(encoder, &dv.list_params, 0, bytemuck::cast_slice(&[self.bricks(), u32::from(whole), 0, 0]))?;
        let mut groups = dv.groups.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = LevelsKey { volume: volume.clone(), l1: l1.clone(), l2: l2.clone() };
        if groups.levels.as_ref().is_none_or(|(k, _)| *k != key) {
            let volume = view(volume);
            let group = |layout, a: &wgpu::TextureView, b: &wgpu::TextureView| {
                gpu.bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("feed bricks"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(a) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(b) },
                    ],
                })
            };
            groups.levels = Some((key, [group(&dv.build1, &volume, l1), group(&dv.build2, l1, l2)]));
        }
        let slot = usize::from(work != self.composed());
        if groups.lists[slot].as_ref().is_none_or(|(b, _)| b != work) {
            let list = gpu.bind_group(&wgpu::BindGroupDescriptor {
                label: Some("feed bricks list"),
                layout: &dv.list_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: work.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: dv.list_params.as_entire_binding() },
                ],
            });
            groups.lists[slot] = Some((work.clone(), list));
        }
        let Some((_, [g1, g2])) = groups.levels.as_ref() else { unreachable!("made above") };
        let Some((_, list)) = groups.lists[slot].as_ref() else { unreachable!("made above") };
        let n = count.unwrap_or(self.bricks());
        let x = n.min(self.max_groups);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("feed bricks"),
            timestamp_writes: None,
        });
        pass.set_bind_group(3, list, &[]);
        for (pipeline, index, group) in [(&dv.level1_list, 0, g1), (&dv.level2_list, 1, g2)] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(index, group, &[]);
            if whole || count.is_some() {
                pass.dispatch_workgroups(x, n.div_ceil(x), 1);
            } else {
                pass.dispatch_workgroups_indirect(self.compose_grid(), 0);
            }
        }
        Ok(())
    }

    /// **The roof by column** (§4.4): every cell column under an 8³ brick a material record
    /// (or a whole material slice) touched since the last call gets `roof_table`'s gap from the
    /// terrain lane, written into `roof` (this world's dims, `R8Uint`, [`ROOF_USAGE`]); the
    /// marks are taken. `whole` rewrites every column. Refused where the device lacks `R8Uint`
    /// storage ([`roof_storage_ok`]).
    pub fn record_roof(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        roof: &wgpu::Texture,
        whole: bool,
    ) -> Result<()> {
        let dv = &self.deriver;
        let Some(pipeline) = &dv.roof else {
            bail!("this device has no R8Uint storage: the roof stays on the CPU path");
        };
        let (w, h, d) = self.dims;
        ensure!(
            (roof.width(), roof.height(), roof.depth_or_array_layers()) == (w, h, d)
                && roof.format() == wgpu::TextureFormat::R8Uint
                && roof.usage().contains(ROOF_USAGE),
            "the roof is not this world's {w}x{h}x{d} R8Uint with {ROOF_USAGE:?}"
        );
        let (bw, bh, bd) = brick_dims(w, h, d);
        let params = [w, h, d, bw, bh, bd, self.dirty_words(), u32::from(whole)];
        upload.bytes(encoder, &dv.roof_params, 0, bytemuck::cast_slice(&params))?;
        let mut groups = dv.groups.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let lanes = [self.terrain.clone(), self.dirty.clone()];
        if groups.roof.as_ref().is_none_or(|(l, t, _)| *l != lanes || t != roof) {
            let view = view(roof);
            let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
                label: Some("feed roof"),
                layout: &dv.roof_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: dv.roof_params.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: self.terrain.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.dirty.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
                ],
            });
            groups.roof = Some((lanes, roof.clone(), group));
        }
        let Some((_, _, group)) = groups.roof.as_ref() else { unreachable!("made above") };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("feed roof"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(bw, bd, 1);
        Ok(())
    }

    /// The columns of the material and water records staged, and of the whole slices
    /// uploaded, since the last take (§4.4's water surfaces and sky-cut). Taken: a withheld
    /// frame's caller keeps them until a drawn frame applies them.
    pub fn take_columns(&mut self) -> FeedColumns {
        self.columns.take(self.dims.0)
    }

    /// `texture` read back in texture order, `texel` bytes a texel (tests and tools; it waits
    /// on the GPU). It needs `COPY_SRC`.
    pub(super) fn read_texture(&self, gpu: &Gpu, texture: &wgpu::Texture, texel: u32) -> Result<Vec<u8>> {
        let (w, h, d) = (texture.width(), texture.height(), texture.depth_or_array_layers());
        let row = (w * texel).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = u64::from(row) * u64::from(h) * u64::from(d);
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed texture read-back"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("feed texture read-back");
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), READ_TIMEOUT)?;
        let mapped = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("feed texture read-back: {e:?}"))?;
        let mut out = Vec::with_capacity((w * h * d * texel) as usize);
        for r in mapped.chunks(row as usize) {
            out.extend_from_slice(&r[..(w * texel) as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok(out)
    }

    /// FEED-STEP: any texture read back in texture order, its format's bytes a texel (tests
    /// and tools; it waits on the GPU). It needs `COPY_SRC`.
    #[doc(hidden)]
    pub fn read_texels(&self, gpu: &Gpu, texture: &wgpu::Texture) -> Result<Vec<u8>> {
        let texel = texture.format().block_copy_size(None)
            .ok_or_else(|| anyhow::anyhow!("{:?} has no single copy size", texture.format()))?;
        self.read_texture(gpu, texture, texel)
    }

    /// An `R8Uint` roof read back in texture order (tests and tools; it waits on the GPU).
    #[doc(hidden)]
    pub fn read_roof(&self, gpu: &Gpu, roof: &wgpu::Texture) -> Result<Vec<u8>> {
        self.read_texture(gpu, roof, 1)
    }

    /// A hierarchy level's class flags (red), x fastest then y then z. Waits on the GPU.
    #[doc(hidden)]
    pub fn read_bricks(&self, gpu: &Gpu, level: &wgpu::Texture) -> Result<Vec<u32>> {
        if level.format() == super::super::render_core::BRICK1_FORMAT {
            return Ok(self.read_texture(gpu, level, 16)?.chunks_exact(16)
                .map(|v| u32::from_le_bytes(v[..4].try_into().unwrap())).collect());
        }
        Ok(bytemuck::pod_collect_to_vec(&self.read_texture(gpu, level, 4)?))
    }
}
