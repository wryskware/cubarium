//! **RF-WORLD: the GPU-resident world** (render-feed plan, `design/render-feed-plan-2026-11-01.md`
//! §1.1, §4.1, §4.6, §5.1).
//!
//! The presenter's world lives in two storage buffers. Cell ids are in texture order
//! `(z·h + y)·w + x`:
//! - the **terrain lane**: material, water and pore bytes in three consecutive planes.
//!   Each plane starts at a word boundary. Tools exchange all three as [`terrain_word`].
//! - the **mark lane**: a directory and 4³ pages of mark words (§2.6, §5.1), 0 where absent.
//!
//! The encoder's change lists ([`LaneLists`], [`MarkList`]) are [`WorldFeed::stage`]d on the
//! CPU, then [`WorldFeed::record_apply`] writes them through the frame's [`Upload`] (its ring
//! slot, or one-shot buffers past it) and scatters them (`shaders/feed_scatter.wgsl`): a lane
//! record writes one byte and leaves the neighbouring cells alone, a mark
//! record stores the whole word, and each record ORs its brick's dirty bit. Loads and
//! resyncs write whole slices instead ([`WorldFeed::upload_whole`]).
//!
//! [`WorldFeed::record_compose`] then rebuilds the volume's texels of the dirty bricks from the
//! lanes and the [`LifeBins`] (§4.2), and [`WorldFeed::record_scrub`] recomposes a few bricks a
//! frame against the volume to heal any brick a dirty mark missed (§4.3): `world_feed/compose.rs`.
//!
//! The derived planes follow from lists (§4.4), `world_feed/derive.rs`:
//! [`WorldFeed::record_hierarchy`] rebuilds the brick hierarchy's blocks (`rcore_bricks.wgsl`'s
//! `level1_list` and `level2_list`) of the bricks the last compose wrote, and
//! [`WorldFeed::record_roof`] (`rcore_roof.wgsl`) the roof of the columns under bricks a
//! material record touched. [`WorldFeed::take_columns`] hands the CPU the columns of the
//! water and material records since the last take, for the water surfaces and the sky-cut.
//!
//! The sky plane is baked from the terrain lane into the resident plane by [`SkyResident`]
//! (`world_feed/sky.rs`, `shaders/sky_resident.wgsl`): a whole bake spread over frames into a
//! back plane, then copied over the live one, and dig cones re-baked from the material
//! records' [`SkyBoxes`]. Nothing comes back to the CPU.
#![forbid(unsafe_code)]

pub(crate) mod compose;
pub(crate) mod derive;
pub(crate) mod life_bins;
mod mark_pages;
pub(crate) mod sky;

pub use compose::{COMPOSE_BUDGET, ComposeStats, FeedCounters, SCRUB, VOLUME_USAGE};
pub use derive::{Columns, FeedColumns, ROOF_USAGE, SkyBox, SkyBoxes, roof_storage_ok};
pub use sky::{SKY_FRAME_STEPS, SKY_USAGE, SkyResident, SkyStep};
pub use life_bins::{LifeBins, LifeCell};

use std::time::Duration;

use anyhow::{Context, Result, ensure};

use super::Gpu;
use super::upload::Upload;
use crate::voxel::{BRICK, PART_NONE, VoxelTexel, brick_dims};
use mark_pages::MarkPages;

pub(crate) const SOURCE: &str = include_str!("../../shaders/feed_scatter.wgsl");

/// The most records one list carries (§4.5). A longer list goes whole ([`WholeSlice`]).
pub const LIST_CAP: usize = 1 << 22;
/// `@workgroup_size` of every entry in `feed_scatter.wgsl`.
const GROUP: u32 = 256;
/// Bytes of the scatter's uniform record (`Params` in the shader).
const PARAMS: u64 = 64;
/// How long a doc-hidden read-back waits.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// The terrain word of one cell: its `Material` code, water byte and pore byte.
#[inline]
pub fn terrain_word(material: u8, water: u8, pore: u8) -> u32 {
    u32::from(material) | u32::from(water) << 8 | u32::from(pore) << 16
}

/// One byte lane of the terrain word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Material,
    Water,
    Pore,
}

impl Lane {
    /// The lane's bit offset in the terrain word.
    pub fn shift(self) -> u32 {
        match self {
            Lane::Material => 0,
            Lane::Water => 8,
            Lane::Pore => 16,
        }
    }
}

/// One lane's changes (§5.1): `vals[k]` is the new byte of `cells[k]`. Cells are in texture
/// order, unique and ascending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneList {
    pub cells: Vec<u32>,
    pub vals: Vec<u8>,
}

/// The three terrain lanes' changes of one version (§5.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaneLists {
    pub material: LaneList,
    pub water: LaneList,
    pub pore: LaneList,
}

/// The mark lane's changes (§5.1): `words[k]` is the new mark word of `cells[k]`, 0 deletes.
/// Cells are in texture order, unique and ascending.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkList {
    pub cells: Vec<u32>,
    pub words: Vec<u32>,
}

/// A whole slice of a lane for a load or a resync (§4.6), from cell `first` on.
#[derive(Clone, Copy, Debug)]
pub enum WholeSlice<'a> {
    /// Whole terrain words.
    Terrain { first: u32, words: &'a [u32] },
    /// Whole mark words.
    Marks { first: u32, words: &'a [u32] },
    /// One byte lane (a list past [`LIST_CAP`]); the cells' other lanes are kept.
    Byte { lane: Lane, first: u32, bytes: &'a [u8] },
}

/// What a `Material` code packs as in the texel (`VoxelTexel::pack_built`'s table): `r`'s
/// material bits, `a` (a built kind, 0 for natural ground) and whether the material holds pore
/// water (`Materials::pore_capacity > 0`, which `texel_of` asks). Read by the compose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FeedMaterial {
    pub r: u8,
    pub a: u8,
    pub porous: bool,
}

impl FeedMaterial {
    /// Code `code`'s entry, from `VoxelTexel::pack_built` itself.
    pub fn of_code(code: u8, porous: bool) -> FeedMaterial {
        let t = VoxelTexel::pack_built(code, PART_NONE, 0, 0.0, true, 0.0, 0);
        FeedMaterial { r: t.0[0], a: t.0[3], porous }
    }
}

/// One scatter dispatch. Mark addresses are appended at record time, after any preceding clear.
struct Batch {
    bytes: Vec<u8>,
    params: [u32; 16],
    records: u32,
}

/// **The resident lanes and their scatter.** See the module header.
pub struct WorldFeed {
    dims: (u32, u32, u32),
    wrap_z: bool,
    materials: Vec<FeedMaterial>,
    terrain: wgpu::Buffer,
    marks: wgpu::Buffer,
    mark_pages: MarkPages,
    /// Three sets of one bit a brick of [`BRICK`]³, in `brick_of` order, u32 words: every dirty
    /// brick, then (from word [`Self::dirty_words`]) the bricks a lane record touched, which
    /// the compose takes first, then (from word `2·dirty_words`) the bricks a material record
    /// touched, which the roof takes.
    dirty: wgpu::Buffer,
    /// The records of one batch, or one whole byte slice. Grows to the largest seen.
    list: wgpu::Buffer,
    params: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    scatter: wgpu::ComputePipeline,
    whole_byte: wgpu::ComputePipeline,
    mark_bricks: wgpu::ComputePipeline,
    staged: Vec<(Batch, MarkList)>,
    max_groups: u32,
    composer: compose::Composer,
    deriver: derive::Deriver,
    /// The columns of the water and material records staged since the last
    /// [`Self::take_columns`].
    columns: derive::ColumnLog,
    /// At or over the highest row any material record or whole slice has made solid
    /// ([`Self::solid_top`]); never lowered.
    solid_top: Option<u32>,
    /// FEED-PACE: what is owed since the lanes last moved ([`Self::compose_owed`],
    /// [`Self::scrub_owed`], [`Self::take_roof_owed`]): bricks at most dirty, bricks of the scrub's
    /// lap still to check, and whether a material brick is marked for the roof.
    owed_bricks: u64,
    owed_scrub: u64,
    owed_roof: bool,
    /// The last compose recorded its bricks and grid ([`Self::skip_compose`] clears it).
    composed_live: bool,
}

fn storage(gpu: &Gpu, label: &str, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16).next_multiple_of(4),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
        mapped_at_creation: false,
    })
}

impl WorldFeed {
    /// The lanes of a `dims` world, all zero (air, dry, no marks), and no brick dirty.
    /// `materials[code]` is each `Material` code's [`FeedMaterial`].
    pub fn new(gpu: &Gpu, dims: (u32, u32, u32), wrap_z: bool, materials: &[FeedMaterial]) -> Result<Self> {
        let (w, h, d) = dims;
        let cells = u64::from(w) * u64::from(h) * u64::from(d);
        ensure!(cells > 0 && cells <= u64::from(u32::MAX), "a world of {cells} cells");
        ensure!(materials.len() <= 256, "{} material codes; a code is a byte", materials.len());
        let limits = gpu.device.limits();
        // Keep the three planes equally sized, even for a one-cell world
        // (storage buffers here have a 16-byte minimum). Shaders use length / 3.
        let lane = cells.next_multiple_of(4).max(8) * 3;
        ensure!(
            lane <= limits.max_storage_buffer_binding_size && lane <= limits.max_buffer_size,
            "a {lane} B lane is over this device's limits"
        );
        let (bw, bh, bd) = brick_dims(w, h, d);
        let bricks = u64::from(bw) * u64::from(bh) * u64::from(bd);
        gpu.validated("the world feed", || {
            let copy_src = wgpu::BufferUsages::COPY_SRC;
            let terrain = storage(gpu, "feed terrain lane", lane, copy_src);
            let mark_pages = MarkPages::new(dims);
            let marks = storage(gpu, "feed mark lane", mark_pages.bytes(), copy_src);
            let dirty = storage(gpu, "feed dirty bricks", bricks.div_ceil(32) * 12, copy_src);
            let list = storage(gpu, "feed list", 64 * 1024, wgpu::BufferUsages::empty());
            let params = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("feed params"),
                size: PARAMS,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("feed scatter"),
                source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
            });
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty,
                count: None,
            };
            let buf = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
            let rw = buf(wgpu::BufferBindingType::Storage { read_only: false });
            let layout = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("feed scatter"),
                entries: &[
                    entry(0, buf(wgpu::BufferBindingType::Uniform)),
                    entry(1, buf(wgpu::BufferBindingType::Storage { read_only: true })),
                    entry(2, rw),
                    entry(3, rw),
                    entry(4, rw),
                ],
            });
            let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("feed scatter"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = |name: &str| {
                crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: gpu.disk_pipeline_cache(),
                })
            };
            let group = Self::bind(gpu, &layout, &params, &list, &terrain, &marks, &dirty);
            let composer = compose::Composer::new(gpu, materials, bricks)?;
            let deriver = derive::Deriver::new(gpu)?;
            Ok(WorldFeed {
                dims,
                wrap_z,
                materials: materials.to_vec(),
                scatter: pipeline("scatter"),
                whole_byte: pipeline("whole_byte"),
                mark_bricks: pipeline("mark_bricks"),
                terrain,
                marks,
                mark_pages,
                dirty,
                list,
                params,
                layout,
                group,
                staged: Vec::new(),
                max_groups: limits.max_compute_workgroups_per_dimension,
                composer,
                deriver,
                columns: derive::ColumnLog::default(),
                solid_top: None,
                owed_bricks: 0,
                owed_scrub: 0,
                owed_roof: false,
                composed_live: false,
            })
        })
    }

    fn bind(
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        list: &wgpu::Buffer,
        terrain: &wgpu::Buffer,
        marks: &wgpu::Buffer,
        dirty: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        fn e(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry { binding, resource: b.as_entire_binding() }
        }
        gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("feed scatter"),
            layout,
            entries: &[e(0, params), e(1, list), e(2, terrain), e(3, marks), e(4, dirty)],
        })
    }

    pub fn dims(&self) -> (u32, u32, u32) {
        self.dims
    }
    pub fn wrap_z(&self) -> bool {
        self.wrap_z
    }
    pub fn materials(&self) -> &[FeedMaterial] {
        &self.materials
    }
    /// Material, water and pore planes in that order, four cells per u32, low byte
    /// first. Each occupies one third of the buffer. Only compose needs all three.
    pub fn terrain(&self) -> &wgpu::Buffer {
        &self.terrain
    }
    /// The mark directory and pages (compose, scrub and plant occupancy). Bind the
    /// current buffer after recording changes, since new pages can grow the lane.
    pub fn marks(&self) -> &wgpu::Buffer {
        &self.marks
    }
    /// The dirty-brick bits: one a brick, `brick_of` order, u32 words (§5.3: RF-LIFE ORs into
    /// words `0..dirty_words()`; the compose takes them). Words from [`Self::dirty_words`] on
    /// are the scatter's own second set (bricks a lane record touched) and from
    /// `2·dirty_words()` its third (bricks a material record touched), which only RF-WORLD
    /// writes.
    pub fn dirty(&self) -> &wgpu::Buffer {
        &self.dirty
    }
    /// **A row at or over the highest solid cell of the lanes** (`None`: nothing has been made
    /// solid): the highest row any material record staged, or whole slice uploaded, has made
    /// solid. Never lowered by a dig, so an upper bound, which is all the sky bake's open-sky
    /// shortcut needs to give the same bytes (a fan from at or over the true top escapes
    /// whole either way); the bound only costs it the fans between the two.
    pub fn solid_top(&self) -> Option<u32> {
        self.solid_top
    }

    /// Raise [`Self::solid_top`] over the cells `first..first + count`, of which `solid(k)` says
    /// whether cell `first + k` is solid: each z slab's rows from the top down to the bound, to
    /// the first with a solid cell.
    fn raise_top(&mut self, first: u32, count: usize, solid: impl Fn(usize) -> bool) {
        let (w, h, _) = (self.dims.0 as usize, self.dims.1 as usize, self.dims.2 as usize);
        let (start, end) = (first as usize, first as usize + count);
        if count == 0 {
            return;
        }
        for z in start / (w * h)..=(end - 1) / (w * h) {
            let lo = self.solid_top.map_or(0, |t| t as usize + 1);
            for y in (lo..h).rev() {
                let row = (z * h + y) * w;
                let (a, b) = (row.max(start), (row + w).min(end));
                if a < b && (a..b).any(|i| solid(i - start)) {
                    self.solid_top = Some(y as u32);
                    break;
                }
            }
        }
    }

    /// FEED-PACE: dirty bits went up for at most `bricks` bricks (into the roof's set too with
    /// `material`): the compose owes them, the scrub owes a whole lap (the lanes moved).
    fn note_dirty(&mut self, bricks: u64, material: bool) {
        // A set of bricks: never more than every brick.
        self.owed_bricks = self.owed_bricks.saturating_add(bricks).min(u64::from(self.bricks()));
        self.owed_scrub = u64::from(self.bricks());
        self.owed_roof |= material;
    }

    /// **FEED-PACE: a compose can find a dirty brick**: since the last compose that took every
    /// one, a scatter, a whole slice, a dirty-all or a scrub has set dirty bits (an upper
    /// bound: a record dirties at most its brick). A caller that ORs bits of its own (the
    /// expansion's `dirty`) composes whatever this says.
    pub fn compose_owed(&self) -> bool {
        self.owed_bricks > 0
    }

    /// **FEED-PACE: the scrub's lap is not done**: the lanes or marks moved since the scrub
    /// last checked every brick. Once it has, against lanes and a volume nothing has written
    /// since, another lap finds nothing.
    pub fn scrub_owed(&self) -> bool {
        self.owed_scrub > 0
    }

    /// FEED-STEP: [`Self::take_roof_owed`] would say so, not taken.
    pub fn roof_owed(&self) -> bool {
        self.owed_roof
    }

    /// FEED-STEP: columns noted since the last [`Self::take_columns`] (a whole slice's or
    /// records'): a take would hand some on.
    pub fn columns_pending(&self) -> bool {
        self.columns.pending()
    }

    /// FEED-PACE: a material record or whole material slice has marked bricks for the roof
    /// since the last take; taken (the caller records [`Self::record_roof`], which clears
    /// the marks, when it was).
    pub fn take_roof_owed(&mut self) -> bool {
        std::mem::take(&mut self.owed_roof)
    }

    /// FEED-PACE: the last [`Self::record_compose`]'s bricks and grid are this frame's (the
    /// light resolve and the hierarchy follow them); false after [`Self::skip_compose`].
    pub fn composed_live(&self) -> bool {
        self.composed_live
    }

    /// **FEED-PACE: no compose this frame**: what reads the last compose's bricks and grid
    /// (the light resolve, the hierarchy) reads none, and, once after a compose, its counts
    /// are zeroed in `encoder`, as a compose that found no dirty brick leaves them.
    pub fn skip_compose(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if std::mem::take(&mut self.composed_live) {
            encoder.clear_buffer(self.composed(), 0, Some(12));
        }
    }

    /// Batches staged and not yet recorded.
    pub fn staged(&self) -> usize {
        self.staged.len()
    }

    /// Words of one dirty set: `bricks.div_ceil(32)`.
    pub fn dirty_words(&self) -> u32 {
        self.bricks().div_ceil(32)
    }

    /// Bricks of [`BRICK`]³ in the world (the last along each axis may be partial).
    pub fn bricks(&self) -> u32 {
        let (bw, bh, bd) = brick_dims(self.dims.0, self.dims.1, self.dims.2);
        bw * bh * bd
    }

    fn cells(&self) -> u32 {
        self.dims.0 * self.dims.1 * self.dims.2
    }

    fn base_params(&self) -> [u32; 16] {
        let (w, h, d) = self.dims;
        let (bw, bh, _) = brick_dims(w, h, d);
        let mut p = [0u32; 16];
        p[..5].copy_from_slice(&[w, h, d, bw, bh]);
        p[13] = self.dirty_words();
        p
    }

    /// Stage one version's lists (§5.1) for the next [`Self::record_apply`]. Lists staged
    /// before it and not yet recorded stay, and are applied first: a later list's byte wins.
    /// Empty lists stage nothing. An error (lengths that differ, cells that are not ascending
    /// and unique or are past the world, a list past [`LIST_CAP`]) stages nothing.
    pub fn stage(&mut self, lanes: &LaneLists, marks: &MarkList) -> Result<()> {
        let n = self.cells();
        let check = |what: &str, cells: &[u32], vals: usize| -> Result<()> {
            ensure!(cells.len() == vals, "the {what} list has {} cells and {vals} values", cells.len());
            ensure!(cells.len() <= LIST_CAP, "the {what} list's {} records are past LIST_CAP", cells.len());
            ensure!(cells.windows(2).all(|p| p[0] < p[1]), "the {what} list's cells are not ascending and unique");
            ensure!(cells.last().is_none_or(|&c| c < n), "the {what} list has a cell past the world's {n}");
            Ok(())
        };
        check("material", &lanes.material.cells, lanes.material.vals.len())?;
        check("water", &lanes.water.cells, lanes.water.vals.len())?;
        check("pore", &lanes.pore.cells, lanes.pore.vals.len())?;
        check("mark", &marks.cells, marks.words.len())?;
        let lists = [&lanes.material, &lanes.water, &lanes.pore];
        let (nm, nw, np, nk) = (lists[0].cells.len(), lists[1].cells.len(), lists[2].cells.len(), marks.cells.len());
        let records = nm + nw + np + nk;
        if records == 0 {
            return Ok(());
        }
        // Terrain cells followed by each lane's bytes from a word boundary. The
        // mark cells and their physical writes follow when the batch is recorded.
        let v0 = (nm + nw + np) as u32;
        let v1 = v0 + nm.div_ceil(4) as u32;
        let v2 = v1 + nw.div_ceil(4) as u32;
        let end = v2 + np.div_ceil(4) as u32;
        let mut bytes = Vec::with_capacity(end as usize * 4 + nk * 12);
        for l in lists {
            bytes.extend_from_slice(bytemuck::cast_slice(&l.cells));
        }
        for l in lists {
            bytes.extend_from_slice(&l.vals);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        debug_assert_eq!(bytes.len(), end as usize * 4);
        let mut params = self.base_params();
        params[5..13].copy_from_slice(&[nm as u32, nw as u32, np as u32, nk as u32, end, v0, v1, v2]);
        self.staged.push((Batch { bytes, params, records: records as u32 }, marks.clone()));
        self.columns.note(self.dims, &lanes.material.cells, &lanes.water.cells);
        let (w, h, _) = self.dims;
        let built = lanes.material.cells.iter().zip(&lanes.material.vals).filter(|(_, v)| **v != 0);
        if let Some(y) = built.map(|(c, _)| c / w % h).max() {
            self.solid_top = self.solid_top.max(Some(y));
        }
        Ok(())
    }

    /// Workgroups for `n` invocations: a second grid dimension past the device's limit.
    fn grid(&self, n: u32) -> (u32, u32) {
        let groups = n.div_ceil(GROUP);
        let x = groups.min(self.max_groups).max(1);
        (x, groups.div_ceil(x))
    }

    /// Grow either scatter target before binding. Copy marks on this same encoder,
    /// after the preceding batches. Compose and occupancy key their groups by buffer.
    fn reserve_scatter(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, bytes: u64) -> Result<()> {
        let mark_bytes = self.mark_pages.bytes();
        if bytes <= self.list.size() && mark_bytes <= self.marks.size() {
            return Ok(());
        }
        let limits = gpu.device.limits();
        let limit = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) / 4 * 4;
        ensure!(bytes <= limit, "a {bytes} B list is over this device's limits");
        ensure!(mark_bytes <= limit, "a {mark_bytes} B mark lane is over this device's limits");
        let ((list, marks, group), fault) = gpu.scoped(|| {
            let list = if bytes > self.list.size() {
                storage(gpu, "feed list", bytes.next_power_of_two().min(limit), wgpu::BufferUsages::empty())
            } else {
                self.list.clone()
            };
            let marks = if mark_bytes > self.marks.size() {
                let size = self.mark_pages.grown_bytes().min(limit);
                storage(gpu, "feed mark lane", size, wgpu::BufferUsages::COPY_SRC)
            } else {
                self.marks.clone()
            };
            let group = Self::bind(gpu, &self.layout, &self.params, &list, &self.terrain, &marks, &self.dirty);
            (list, marks, group)
        });
        if let Some(error) = fault { anyhow::bail!("growing the world feed: {error}"); }
        if marks != self.marks {
            encoder.copy_buffer_to_buffer(&self.marks, 0, &marks, 0, self.marks.size());
        }
        self.list = list;
        self.marks = marks;
        self.group = group;
        Ok(())
    }

    fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        pipeline: &wgpu::ComputePipeline,
        params: &[u32; 16],
        invocations: u32,
    ) -> Result<()> {
        if invocations == 0 {
            return Ok(());
        }
        upload.bytes(encoder, &self.params, 0, bytemuck::cast_slice(params))?;
        let (x, y) = self.grid(invocations);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("feed scatter"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(x, y, 1);
        Ok(())
    }

    fn record_batch(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        mut batch: Batch,
        marks: impl Iterator<Item = (u32, u32)>,
    ) -> Result<()> {
        let start = batch.bytes.len();
        let undo = self.mark_pages.writes(self.dims, marks, |address, word| {
            batch.bytes.extend_from_slice(bytemuck::bytes_of(&[address, word]));
        });
        let writes = ((batch.bytes.len() - start) / 8) as u32;
        batch.params[14] = (start / 4) as u32;
        batch.params[15] = writes;
        let recorded = (|| {
            self.reserve_scatter(gpu, encoder, batch.bytes.len() as u64)?;
            upload.bytes(encoder, &self.list, 0, &batch.bytes)?;
            self.dispatch(encoder, upload, &self.scatter, &batch.params, batch.records.max(writes))
        })();
        if recorded.is_err() { self.mark_pages.rollback(undo); }
        // Whatever was recorded of a failed batch may have set bits too.
        self.note_dirty(u64::from(batch.records.max(writes)), batch.params[5] > 0);
        recorded
    }

    /// Write every staged batch through `upload` and scatter it in staging order.
    /// Like the compose cursor, the page allocator advances on recording. Submit
    /// recorded feed commands in order, including when the picture is withheld.
    /// On error submit the recorded prefix, then re-stage the lists. A failed
    /// dispatch rolls its page edits back and earlier writes are idempotent.
    pub fn record_apply(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, upload: &mut Upload<'_>) -> Result<()> {
        for (mut batch, marks) in std::mem::take(&mut self.staged) {
            batch.bytes.extend_from_slice(bytemuck::cast_slice(&marks.cells));
            self.record_batch(gpu, encoder, upload, batch, marks.cells.into_iter().zip(marks.words))?;
        }
        Ok(())
    }

    /// Bricks of every cell from `first` for `count` cells dirty: whole `z` layers of bricks,
    /// a superset (the compose of a load takes every brick anyway).
    /// With `material`, the bricks go into the roof's set too.
    fn mark_cells(&mut self, encoder: &mut wgpu::CommandEncoder, upload: &mut Upload<'_>, first: u32, count: u32, material: bool) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        let (w, h, d) = self.dims;
        let (bw, bh, _) = brick_dims(w, h, d);
        let (z0, z1) = (first / (w * h), (first + count - 1) / (w * h));
        let (b0, b1) = ((z0 / BRICK) * bh * bw, (z1 / BRICK + 1) * bh * bw);
        let mut params = self.base_params();
        params[9] = b0;
        params[10] = b1;
        params[11] = u32::from(material);
        let words = b1.div_ceil(32) - b0 / 32;
        self.note_dirty(u64::from(b1 - b0), material);
        self.dispatch(encoder, upload, &self.mark_bricks, &params, words)
    }

    /// The sim already sends one byte per cell in texture order. Copy whole
    /// words directly. At a partial word only replace the bytes in this slice.
    fn upload_lane(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        lane: Lane,
        first: u32,
        bytes: &[u8],
    ) -> Result<()> {
        let plane = lane.shift() / 8;
        let head = (first.wrapping_neg() & 3) as usize;
        let (prefix, rest) = bytes.split_at(head.min(bytes.len()));
        let (body, suffix) = rest.split_at(rest.len() / 4 * 4);
        let start = first + prefix.len() as u32;
        let offset = u64::from(plane) * (self.terrain.size() / 3) + u64::from(start);
        upload.bytes(encoder, &self.terrain, offset, body)?;
        for (cell, edge) in [(first, prefix), (start + body.len() as u32, suffix)] {
            if edge.is_empty() {
                continue;
            }
            let mut packed = [0; 4];
            packed[..edge.len()].copy_from_slice(edge);
            let mut params = self.base_params();
            params[5] = edge.len() as u32;
            params[9] = cell;
            params[10] = plane;
            params[11] = u32::from_le_bytes(packed);
            self.dispatch(encoder, upload, &self.whole_byte, &params, edge.len() as u32)?;
        }
        Ok(())
    }

    /// **Whole slices** (§4.6: a load, an install, a list past [`LIST_CAP`]): each written into
    /// its lane in order through `upload`, and the bricks it covers marked dirty. A load sends
    /// both lanes in slices over several frames (32 MiB a frame) and withholds the frames until
    /// the last; nothing here is drawn from until the compose runs.
    pub fn upload_whole(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        slices: &[WholeSlice<'_>],
    ) -> Result<()> {
        let n = u64::from(self.cells());
        for slice in slices {
            let (first, count) = match *slice {
                WholeSlice::Terrain { first, words } | WholeSlice::Marks { first, words } => (first, words.len()),
                WholeSlice::Byte { first, bytes, .. } => (first, bytes.len()),
            };
            ensure!(u64::from(first) + count as u64 <= n, "a whole slice past the world's {n} cells");
            match *slice {
                WholeSlice::Terrain { first, words } => {
                    // Tools can still send all three values together. Split
                    // them in bounded batches, reusing the same scratch space.
                    let mut bytes = Vec::new();
                    let mut at = first;
                    for chunk in words.chunks(64 * 1024) {
                        for lane in [Lane::Material, Lane::Water, Lane::Pore] {
                            bytes.clear();
                            bytes.extend(chunk.iter().map(|w| (w >> lane.shift()) as u8));
                            self.upload_lane(encoder, upload, lane, at, &bytes)?;
                        }
                        at += chunk.len() as u32;
                    }
                    self.raise_top(first, words.len(), |k| words[k] & 0xff != 0);
                }
                WholeSlice::Marks { first, words } => {
                    // Bound the temporary list even for a dense install. mark_cells
                    // below handles the dirty bits, as for other whole slices.
                    let mut cell = first;
                    for chunk in words.chunks(64 * 1024) {
                        let batch = Batch { bytes: Vec::new(), params: self.base_params(), records: 0 };
                        self.record_batch(gpu, encoder, upload, batch, (cell..).zip(chunk.iter().copied()))?;
                        cell += chunk.len() as u32;
                    }
                }
                WholeSlice::Byte { lane, first, bytes } => {
                    if lane == Lane::Material {
                        self.raise_top(first, bytes.len(), |k| bytes[k] != 0);
                    }
                    self.upload_lane(encoder, upload, lane, first, bytes)?;
                }
            }
            let (material, water) = match *slice {
                WholeSlice::Terrain { .. } => (true, true),
                WholeSlice::Marks { .. } => (false, false),
                WholeSlice::Byte { lane, .. } => (lane == Lane::Material, lane != Lane::Pore),
            };
            self.columns.all(material, water);
            self.mark_cells(encoder, upload, first, count as u32, material)?;
        }
        Ok(())
    }

    /// **Every brick dirty**, the roof's set too (RF-SWITCH: a new volume over the same lanes
    /// is composed whole), recorded into `encoder`.
    pub fn dirty_all(&mut self, encoder: &mut wgpu::CommandEncoder, upload: &mut Upload<'_>) -> Result<()> {
        self.columns.all(true, true);
        self.mark_cells(encoder, upload, 0, self.cells(), true)
    }

    /// **Every mark gone** (RF-SWITCH: a whole mark list, a load or a resync, clears the lane
    /// before its records scatter): the mark lane zeroed and every brick marked dirty, recorded
    /// into `encoder` before the staged batches it precedes ([`Self::record_apply`]).
    pub fn clear_marks(&mut self, encoder: &mut wgpu::CommandEncoder, upload: &mut Upload<'_>) -> Result<()> {
        self.mark_cells(encoder, upload, 0, self.cells(), false)?;
        encoder.clear_buffer(&self.marks, 0, None);
        self.mark_pages.clear();
        Ok(())
    }

    fn read_u32(&self, gpu: &Gpu, b: &wgpu::Buffer, words: u64) -> Result<Vec<u32>> {
        let bytes = words * 4;
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed read-back"),
            size: bytes.max(4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("feed read-back");
        encoder.copy_buffer_to_buffer(b, 0, &read, 0, bytes);
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = read.slice(..bytes);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), READ_TIMEOUT).context("the feed read-back")?;
        let out = bytemuck::cast_slice(&slice.get_mapped_range().map_err(|e| anyhow::anyhow!("feed read-back: {e:?}"))?).to_vec();
        read.unmap();
        Ok(out)
    }

    /// The terrain lane, read back (tests and tools; it waits on the GPU).
    #[doc(hidden)]
    pub fn read_terrain(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let words = self.read_u32(gpu, &self.terrain, self.terrain.size() / 4)?;
        let bytes: &[u8] = bytemuck::cast_slice(&words);
        let stride = bytes.len() / 3;
        Ok((0..self.cells() as usize)
            .map(|i| terrain_word(bytes[i], bytes[stride + i], bytes[2 * stride + i]))
            .collect())
    }

    /// The mark lane, read back (tests and tools; it waits on the GPU).
    #[doc(hidden)]
    pub fn read_marks(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let words = self.read_u32(gpu, &self.marks, self.marks.size() / 4)?;
        Ok(MarkPages::unpack(self.dims, &words))
    }

    /// The dirty-brick bits, read back (tests and tools; it waits on the GPU).
    #[doc(hidden)]
    pub fn read_dirty(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        self.read_u32(gpu, &self.dirty, u64::from(self.dirty_words()))
    }
}

#[cfg(test)]
#[path = "world_feed_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "world_feed_compose_tests.rs"]
mod compose_tests;

#[cfg(test)]
#[path = "world_feed_derive_tests.rs"]
mod derive_tests;

#[cfg(test)]
#[path = "world_feed_sky_tests.rs"]
mod sky_tests;

#[cfg(test)]
#[path = "world_feed_bench_tests.rs"]
mod bench_tests;
