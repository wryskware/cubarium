//! **The compose and the rolling scrub** (render-feed plan §4.2, §4.3, §4.5), on
//! `shaders/feed_compose.wgsl`.
//!
//! [`WorldFeed::record_compose`] takes at most `budget` dirty bricks, the bricks a lane record
//! touched first (the scatter's second dirty set), clears their dirty bits, and writes their
//! their terrain and mark texels into the volume. The hosted feed passes no bins or canopy.
//! Stamped-volume tools can additionally supply [`LifeBins`] and a canopy plane:
//! - **solid** (`Material` code not 0): the terrain texel, `VoxelTexel::pack_built`'s bytes
//!   from the material table, the water byte and (porous materials only) the pore byte;
//! - **air**: of the mark lane's word (priority 0 with *over plants*, else 3) and the bins'
//!   entries (a leaving plant only where the cell is dry and holds no vine), the lowest
//!   `(priority, slot, entry order)` wins, the lane's mark on a tie. A mark writes its life
//!   bits, `b` (or, with *b from canopy* and a lit canopy plane, the column's transmission
//!   above the cell as a nibble) and `a`; a plant cell its life bits, its `b` and `a` = 0;
//!   plain air `g` = water.
//!
//! Bricks past the budget stay dirty for the next frame. [`WorldFeed::record_scrub`] recomposes
//! `bricks` bricks round robin against the volume (a brick already dirty is skipped) and marks
//! a brick that differs dirty, counting the texels; record it before the frame's compose so
//! the fix lands that frame.
#![forbid(unsafe_code)]

use anyhow::{Result, ensure};

use super::super::Gpu;
use super::super::upload::Upload;
use super::{FeedMaterial, GROUP, LifeBins, READ_TIMEOUT, WorldFeed};
use crate::voxel::VoxelTexel;

pub(crate) const SOURCE: &str = concat!(
    include_str!("../../../shaders/feed_compose.wgsl"),
    "\n",
    include_str!("../../../shaders/feed_marks.wgsl"),
);

/// Bricks the rolling scrub takes a frame by default (§4.3): World 5's 131,072 bricks in 32
/// frames.
pub const SCRUB: u32 = 4096;
/// The most bricks one compose writes by default (§4.5).
pub const COMPOSE_BUDGET: u32 = 32_768;
/// What the volume texture needs for the compose to write it and the scrub to read it.
pub const VOLUME_USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING);

/// Words before the brick list in the work buffer.
const HEADER: u64 = 8;
const PARAMS: u64 = 64;

/// What one [`WorldFeed::record_compose`] recorded. The GPU's counts of the frame are in
/// [`WorldFeed::read_counters`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeStats {
    /// The brick budget applied (the one asked, clamped to the world's bricks and the
    /// device's grid).
    pub budget: u32,
}

/// The compose and scrub counts on the GPU (doc-hidden read-back).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedCounters {
    /// Dirty bricks the last compose saw.
    pub seen: u32,
    /// Bricks the last compose wrote.
    pub composed: u32,
    /// Bricks the last compose left dirty for the next frame.
    pub deferred: u32,
    /// `scrub_fixed_texels`: texels the scrub found stale, a running total.
    pub scrub_fixed_texels: u32,
    /// Bricks the scrub found stale, a running total.
    pub scrub_fixed_bricks: u32,
}

/// The compose's pipelines and buffers, held by [`WorldFeed`].
pub(super) struct Composer {
    params: wgpu::Buffer,
    materials: wgpu::Buffer,
    /// Counts, then the bricks of the last compose (see the shader's header).
    work: wgpu::Buffer,
    args: wgpu::Buffer,
    args_group: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    layout_out: wgpu::BindGroupLayout,
    layout_in: wgpu::BindGroupLayout,
    gather_first: wgpu::ComputePipeline,
    gather_rest: wgpu::ComputePipeline,
    grid: wgpu::ComputePipeline,
    compose: wgpu::ComputePipeline,
    scrub: wgpu::ComputePipeline,
    no_canopy: wgpu::TextureView,
    unused_bins: wgpu::Buffer,
    /// The next brick the scrub takes.
    cursor: u32,
    /// The bind groups of the last compose and scrub, kept while every resource they bind is
    /// the same one (a quiet frame makes none; see [`ComposeGroups`]).
    groups: ComposeGroups,
}

/// PRESENTER-QUIET: the compose's and the scrub's bind groups, each with the resources it binds
/// that the [`Composer`] does not own for life. The composer's own `params`, `materials`,
/// `work`, `no_canopy` and `unused_bins` are made once in [`Composer::new`] and never replaced,
/// so they need no key. A group is rebuilt when any keyed resource is another one (a replaced
/// lane, new bins, another canopy plane, a regrown volume), never left pointing at a replaced
/// one; the key holds its resources alive no longer than the group does.
#[derive(Default)]
struct ComposeGroups {
    /// "feed compose" (group 0 of both passes).
    lanes: Option<(LanesKey, wgpu::BindGroup)>,
    /// "feed compose volume": the volume the compose writes.
    out: Option<(wgpu::Texture, wgpu::BindGroup)>,
    /// "feed scrub volume": the volume the scrub reads.
    scrub_in: Option<(wgpu::Texture, wgpu::BindGroup)>,
}

/// What "feed compose" binds besides the composer's own: the terrain and mark lanes, the dirty
/// sets, the bins (`None`: the composer's unused ones) and the canopy plane (`None`: the
/// composer's one texel).
#[derive(PartialEq)]
struct LanesKey {
    terrain: wgpu::Buffer,
    marks: wgpu::Buffer,
    dirty: wgpu::Buffer,
    bins: Option<(wgpu::Buffer, wgpu::Buffer)>,
    canopy: Option<wgpu::Texture>,
}

/// The material table as the shader reads it: `r | a << 8 | porous << 16` per code.
fn material_words(materials: &[FeedMaterial]) -> [u32; 256] {
    let mut words = [0u32; 256];
    for (code, word) in words.iter_mut().enumerate() {
        let m = materials.get(code).copied().unwrap_or_else(|| FeedMaterial::of_code(code as u8, false));
        *word = u32::from(m.r) | u32::from(m.a) << 8 | u32::from(m.porous) << 16;
    }
    words
}

impl Composer {
    pub(super) fn new(gpu: &Gpu, materials: &[FeedMaterial], bricks: u64) -> Result<Composer> {
        let uniform = |label, size| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let params = uniform("feed compose params", PARAMS);
        let table = uniform("feed materials", 1024);
        gpu.queue.write_buffer(&table, 0, bytemuck::cast_slice(&material_words(materials)));
        let work = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed compose work"),
            size: (HEADER + bricks) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let args = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed compose grid"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            mapped_at_creation: false,
        });
        let no_canopy = gpu
            .texture(
                "feed no canopy",
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                wgpu::TextureDimension::D2,
                wgpu::TextureFormat::Rgba16Uint,
                wgpu::TextureUsages::TEXTURE_BINDING,
            )
            .create_view(&Default::default());
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("feed compose"),
            source: wgpu::ShaderSource::Wgsl(LifeBins::compose_source(SOURCE).into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let buf = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
        let ro = buf(wgpu::BufferBindingType::Storage { read_only: true });
        let rw = buf(wgpu::BufferBindingType::Storage { read_only: false });
        let un = buf(wgpu::BufferBindingType::Uniform);
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let layout0 = layout(
            "feed compose",
            &[
                entry(0, un),
                entry(1, un),
                entry(2, ro),
                entry(3, ro),
                entry(4, rw),
                entry(5, ro),
                entry(6, ro),
                entry(7, rw),
                entry(
                    8,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        );
        let layout_out = layout(
            "feed compose volume",
            &[entry(
                0,
                wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba8Uint,
                    view_dimension: wgpu::TextureViewDimension::D3,
                },
            )],
        );
        let layout_in = layout(
            "feed scrub volume",
            &[entry(
                1,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D3,
                    multisampled: false,
                },
            )],
        );
        let layout_args = layout("feed compose grid", &[entry(2, rw)]);
        let pipeline = |name: &str, groups: &[Option<&wgpu::BindGroupLayout>]| {
            let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: groups,
                immediate_size: 0,
            });
            crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: gpu.disk_pipeline_cache(),
            })
        };
        let args_group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("feed compose grid"),
            layout: &layout_args,
            entries: &[wgpu::BindGroupEntry { binding: 2, resource: args.as_entire_binding() }],
        });
        Ok(Composer {
            gather_first: pipeline("gather_first", &[Some(&layout0)]),
            gather_rest: pipeline("gather_rest", &[Some(&layout0)]),
            grid: pipeline("grid", &[Some(&layout0), Some(&layout_args)]),
            compose: pipeline("compose", &[Some(&layout0), Some(&layout_out)]),
            scrub: pipeline("scrub", &[Some(&layout0), Some(&layout_in)]),
            params,
            materials: table,
            work,
            args,
            args_group,
            layout: layout0,
            layout_out,
            layout_in,
            no_canopy,
            unused_bins: super::super::upload::buffer(gpu, "unused compose bins", 16, wgpu::BufferUsages::STORAGE),
            cursor: 0,
            groups: ComposeGroups::default(),
        })
    }
}

impl WorldFeed {
    /// The volume is `dims` of `Rgba8Uint` with [`VOLUME_USAGE`]; the canopy plane, if any,
    /// `w × 2d` of `Rgba16Uint` (the shaders' `canopyTex`).
    fn check_inputs(&self, volume: &wgpu::Texture, bins: Option<&LifeBins>, canopy: Option<&wgpu::Texture>) -> Result<()> {
        let (w, h, d) = self.dims;
        ensure!(
            (volume.width(), volume.height(), volume.depth_or_array_layers()) == (w, h, d)
                && volume.dimension() == wgpu::TextureDimension::D3
                && volume.format() == wgpu::TextureFormat::Rgba8Uint,
            "the volume is not this world's {w}x{h}x{d} Rgba8Uint"
        );
        ensure!(volume.usage().contains(VOLUME_USAGE), "the volume lacks {VOLUME_USAGE:?}");
        if let Some(bins) = bins { ensure!(
            bins.bricks == self.bricks()
                && bins.offsets.size() >= (u64::from(self.bricks()) + 1) * 4 && bins.cells.size() >= 16,
            "the life bins are not this world's {} bricks",
            self.bricks()
        ); }
        if let Some(c) = canopy {
            ensure!(
                (c.width(), c.height()) == (w, 2 * d) && c.format() == wgpu::TextureFormat::Rgba16Uint,
                "the canopy plane is not {w}x{} Rgba16Uint",
                2 * d
            );
        }
        Ok(())
    }

    fn compose_params(&self, budget: u32, canopy: bool, terrain_only: bool, scrub: (u32, u32)) -> [u32; 16] {
        let (w, h, d) = self.dims;
        let (bw, bh, bd) = crate::voxel::brick_dims(w, h, d);
        let mut p = [0u32; 16];
        p[..13].copy_from_slice(&[
            w,
            h,
            d,
            bw,
            bh,
            bd,
            self.bricks(),
            self.dirty_words(),
            budget,
            u32::from(canopy),
            scrub.0,
            scrub.1,
            u32::from(terrain_only),
        ]);
        p
    }

    /// "feed compose", made only when a resource it binds is not the one it bound last.
    fn compose_group(&mut self, gpu: &Gpu, bins: Option<&LifeBins>, canopy: Option<&wgpu::Texture>) -> wgpu::BindGroup {
        let key = LanesKey {
            terrain: self.terrain.clone(),
            marks: self.marks.clone(),
            dirty: self.dirty.clone(),
            bins: bins.map(|b| (b.offsets.clone(), b.cells.clone())),
            canopy: canopy.cloned(),
        };
        if let Some((k, group)) = &self.composer.groups.lanes
            && *k == key
        {
            return group.clone();
        }
        let c = &self.composer;
        fn e(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }
        }
        let canopy_view = canopy.map(|t| t.create_view(&Default::default()));
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("feed compose"),
            layout: &c.layout,
            entries: &[
                e(0, &c.params),
                e(1, &c.materials),
                e(2, &self.terrain),
                e(3, &self.marks),
                e(4, &self.dirty),
                e(5, bins.map_or(&c.unused_bins, |b| &b.offsets)),
                e(6, bins.map_or(&c.unused_bins, |b| &b.cells)),
                e(7, &c.work),
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::TextureView(canopy_view.as_ref().unwrap_or(&c.no_canopy)),
                },
            ],
        });
        self.composer.groups.lanes = Some((key, group.clone()));
        group
    }

    /// A one-entry group of `volume`'s whole view at `binding` in `layout`, kept in `slot`
    /// while `volume` is the same texture.
    fn volume_group(
        gpu: &Gpu,
        slot: &mut Option<(wgpu::Texture, wgpu::BindGroup)>,
        label: &str,
        layout: &wgpu::BindGroupLayout,
        binding: u32,
        volume: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        if let Some((t, group)) = slot.as_ref()
            && t == volume
        {
            return group.clone();
        }
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(&volume.create_view(&Default::default())),
            }],
        });
        *slot = Some((volume.clone(), group.clone()));
        group
    }

    /// **The compose** (§4.2, §4.5): at most `budget` dirty bricks (lane-record bricks first)
    /// are taken from the dirty sets and their texels written into `volume` from the lanes,
    /// the mark lane and `bins`. `canopy` is the lit tier's canopy plane, which a mark with
    /// *b from canopy* reads; without it such a mark writes its own `b`. Bricks past the
    /// budget stay dirty. See the module header for the texel rule.
    #[allow(clippy::too_many_arguments)]
    pub fn record_compose<'a>(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        volume: &wgpu::Texture,
        bins: impl Into<Option<&'a LifeBins>>,
        canopy: Option<&wgpu::Texture>,
        budget: u32,
    ) -> Result<ComposeStats> {
        let bins = bins.into();
        self.check_inputs(volume, bins, canopy)?;
        let budget = budget.min(self.bricks()).min(self.max_groups);
        let stats = ComposeStats { budget };
        encoder.clear_buffer(&self.composer.work, 0, Some(12));
        if budget == 0 {
            return Ok(stats);
        }
        self.owed_bricks = self.owed_bricks.saturating_sub(u64::from(budget));
        self.composed_live = true;
        upload.bytes(encoder, &self.composer.params, 0, bytemuck::cast_slice(&self.compose_params(budget, canopy.is_some(), bins.is_none(), (0, 0))))?;
        let group = self.compose_group(gpu, bins, canopy);
        let c = &mut self.composer;
        let out = Self::volume_group(gpu, &mut c.groups.out, "feed compose volume", &c.layout_out, 0, volume);
        let c = &self.composer;
        let (x, y) = self.grid(self.dirty_words());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("feed compose"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &group, &[]);
        pass.set_pipeline(&c.gather_first);
        pass.dispatch_workgroups(x, y, 1);
        pass.set_pipeline(&c.gather_rest);
        pass.dispatch_workgroups(x, y, 1);
        pass.set_pipeline(&c.grid);
        pass.set_bind_group(1, &c.args_group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        pass.set_pipeline(&c.compose);
        pass.set_bind_group(1, &out, &[]);
        pass.dispatch_workgroups_indirect(&c.args, 0);
        Ok(stats)
    }

    /// **The rolling scrub** (§4.3): the next `bricks` bricks round robin are composed as
    /// [`Self::record_compose`] would (with the same `bins` and `canopy`) and compared with
    /// `volume`. A brick that differs is marked dirty and its differing texels are added to
    /// `scrub_fixed_texels` ([`Self::read_counters`]); a brick already dirty is skipped.
    /// Record it before the frame's compose, which then rewrites the brick.
    #[allow(clippy::too_many_arguments)]
    pub fn record_scrub<'a>(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        volume: &wgpu::Texture,
        bins: impl Into<Option<&'a LifeBins>>,
        canopy: Option<&wgpu::Texture>,
        bricks: u32,
    ) -> Result<()> {
        let bins = bins.into();
        self.check_inputs(volume, bins, canopy)?;
        let total = self.bricks();
        let n = bricks.min(total);
        if n == 0 {
            return Ok(());
        }
        let first = self.composer.cursor;
        self.composer.cursor = ((u64::from(first) + u64::from(n)) % u64::from(total)) as u32;
        // FEED-PACE: the lap moves on, and the compose owes any brick it marks.
        self.owed_scrub = self.owed_scrub.saturating_sub(u64::from(n));
        self.owed_bricks = self.owed_bricks.saturating_add(u64::from(n)).min(u64::from(total));
        upload.bytes(encoder, &self.composer.params, 0, bytemuck::cast_slice(&self.compose_params(0, canopy.is_some(), bins.is_none(), (first, n))))?;
        let group = self.compose_group(gpu, bins, canopy);
        let c = &mut self.composer;
        let vol = Self::volume_group(gpu, &mut c.groups.scrub_in, "feed scrub volume", &c.layout_in, 1, volume);
        let c = &self.composer;
        let x = n.min(self.max_groups);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("feed scrub"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&c.scrub);
        pass.set_bind_group(0, &group, &[]);
        pass.set_bind_group(1, &vol, &[]);
        pass.dispatch_workgroups(x, n.div_ceil(x), 1);
        Ok(())
    }

    /// The work buffer: word 1 is the last compose's brick count and its bricks start at word
    /// 8 (the hierarchy reads them, `derive.rs`).
    pub(crate) fn composed(&self) -> &wgpu::Buffer {
        &self.composer.work
    }

    /// The last compose's indirect grid: one workgroup a brick it wrote.
    pub(crate) fn compose_grid(&self) -> &wgpu::Buffer {
        &self.composer.args
    }

    /// RF-SWITCH 4b (the bench's `scrub_fixed_texels`): copy the scrub's running count of
    /// stale texels fixed (a `u32`) to `dst` at `offset`, in `encoder`'s order: a frame
    /// reads it back without waiting.
    pub fn copy_scrub_fixed(&self, encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, offset: u64) {
        encoder.copy_buffer_to_buffer(&self.composer.work, 12, dst, offset, 4);
    }

    /// The compose and scrub counts, read back (tests and tools; it waits on the GPU).
    #[doc(hidden)]
    pub fn read_counters(&self, gpu: &Gpu) -> Result<FeedCounters> {
        let w = self.read_u32(gpu, &self.composer.work, 5)?;
        Ok(FeedCounters {
            seen: w[0],
            composed: w[1],
            deferred: w[2],
            scrub_fixed_texels: w[3],
            scrub_fixed_bricks: w[4],
        })
    }

    /// `volume` read back in texture order (tests and tools; it waits on the GPU). It needs
    /// `COPY_SRC`.
    #[doc(hidden)]
    pub fn read_volume(&self, gpu: &Gpu, volume: &wgpu::Texture) -> Result<Vec<VoxelTexel>> {
        let (w, h, d) = self.dims;
        let row = (u64::from(w) * 4).next_multiple_of(256);
        let size = row * u64::from(h) * u64::from(d);
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed volume read-back"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("feed volume read-back");
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: volume,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        );
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), READ_TIMEOUT)?;
        let mapped = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("feed volume read-back: {e:?}"))?;
        let mut out = Vec::with_capacity((w * h * d) as usize);
        for r in mapped.chunks(row as usize) {
            out.extend(r[..(w * 4) as usize].chunks(4).map(|t| VoxelTexel([t[0], t[1], t[2], t[3]])));
        }
        drop(mapped);
        buffer.unmap();
        Ok(out)
    }
}

const _: () = assert!(GROUP == 256);
