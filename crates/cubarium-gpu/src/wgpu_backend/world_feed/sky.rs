//! **The resident sky** (render-feed plan §4.4, "Sky"): SKY-PLANES' fan baked from the resident
//! terrain lane into the resident `R8Uint` sky plane, with nothing read back to the CPU.
//!
//! - **A whole bake** ([`SkyResident::bake_whole`]: a load, a resync, a whole material slice)
//!   goes into a back plane, a run of plane words a frame within the frame's budget of fan loop
//!   steps ([`SkyResident::bake_step`]; SKY-BAKE-BOUND's cost model, `sky_bake::row_costs`),
//!   then the back plane is copied over the live one in the frame of its last words. Until then
//!   the live plane keeps what it had.
//! - **A region re-bake** ([`SkyResident::bake_region`]) re-bakes the cells of a box of material
//!   records' cone whose byte can change, into the live plane (RF-SWITCH's port of
//!   `LocalSky::plan`'s touch filter; RF-SKY lists them on the CPU): a cell in the box itself,
//!   or a cell one of whose rays has a sample in the box. For each plane row at or under the
//!   box's top and each ray, those cells are a box of the row (the ray's samples in the box's
//!   rows lie between its first and last there: a ray is a straight line), x round the ring and
//!   z clipped (wrapped on a torus); a row's boxes are merged where one costs no more than two.
//!   On the GPU a listed cell outside the box that is solid or at or over the open-sky row is
//!   left alone. Every other cell keeps its byte. Regions go first each frame, then the whole
//!   bake takes what is left of the budget.
//! - **RF-SKY: every ray of a frame's cells in parallel** (`sky_resident.wgsl`): one invocation
//!   a ray of a cell ORs its escape into the cell's mask, then one a cell writes the byte. A
//!   frame's GPU time is then its fan steps over the GPU's throughput, not one invocation's
//!   march through four cells' 68 rays (RF-WORLD's shape: 14 ms frames on the 5090 at any
//!   budget, the GPU nearly idle).
//! - **Digs during a whole bake.** While one runs, region rows are written into both planes: a
//!   back-plane word baked before a dig is then fixed by the dig's region, so the plane copied
//!   over at the end is the plane of the lanes at that frame. A cell is only ever baked from
//!   the lanes of the frame it is baked in.
//!
//! The open-sky shortcut's row is [`WorldFeed::solid_top`], an upper bound of the highest solid
//! row: the same bytes as the true top (`sky_fan.wgsl`). The budget's costs use it too.
#![forbid(unsafe_code)]

use std::collections::VecDeque;

use anyhow::{Result, bail, ensure};

use super::super::Gpu;
use super::super::sky_bake::{PlaneCosts, SkyBakeTables};
use super::super::upload::Upload;
use super::derive::{SkyBox, SkyBoxes};
use super::{WorldFeed, roof_storage_ok};

pub(crate) const SOURCE: &str = concat!(include_str!("../../../shaders/sky_resident.wgsl"), "\n", include_str!("../../../shaders/sky_fan.wgsl"));

/// What the live sky plane needs for [`SkyResident::bake_step`] to write it: storage writes
/// (`R8Uint`, an adapter-specific format feature: [`roof_storage_ok`]), the draw passes' reads,
/// and the copy of a finished whole bake.
pub const SKY_USAGE: wgpu::TextureUsages =
    wgpu::TextureUsages::STORAGE_BINDING.union(wgpu::TextureUsages::TEXTURE_BINDING).union(wgpu::TextureUsages::COPY_DST);

/// `@workgroup_size` of every entry; cells a region group bakes.
const GROUP: u32 = 64;
/// Bytes of the kernel's `Params` and of one region `Row`.
const PARAMS: u64 = 48;
const ROW: u64 = 64;
/// Rays of the fan: the cast passes' grid depth.
const RAYS: u32 = 17;
/// Cells the regions, and the whole bake, may bake in one frame at most: each half of the
/// masks buffer (4 MiB). Only cheap cells (over the open-sky row, a cost of 1) reach it.
const MAX_CELLS: u64 = 1 << 20;

/// **The app's budget of fan loop steps a frame** ([`SkyResident::bake_step`]), by the cost
/// model (an upper bound: a ray that meets terrain stops sooner). RF-SKY, World 5's bench on
/// the 5090 (512 × 256 × 512, every ray in parallel): 2^27 bakes the whole plane in 3,439
/// frames (about 57 s at 60 fps) for 0.78 s of GPU, the worst frame 0.52 ms; 2^24 took 3.5 s
/// of GPU over 27,546 frames, 2^28 0.61 s over 1,720 with a 0.74 ms worst frame.
pub const SKY_FRAME_STEPS: u64 = 1 << 27;

/// One plane row of a region's cone, queued: `xlen` cells from `x0` round the ring by `zlen` from
/// `z0`, `groups` of [`GROUP`] cells, of which `done` are baked.
#[derive(Clone, Copy, Debug)]
struct RegionRow {
    y: u32,
    x0: u32,
    xlen: u32,
    z0: u32,
    zlen: u32,
    groups: u32,
    done: u32,
    /// The source box (`bx0`, `bxlen`, `bz0`, `bzlen`, `lo`, `top`): its cells are re-baked
    /// whatever they hold.
    source: [u32; 6],
}

impl RegionRow {
    fn new(y: u32, (x0, xlen): (u32, u32), (z0, zlen): (u32, u32), source: [u32; 6]) -> Self {
        let groups = (u64::from(xlen) * u64::from(zlen)).div_ceil(u64::from(GROUP)) as u32;
        RegionRow { y, x0, xlen, z0, zlen, groups, done: 0, source }
    }
}

/// What one [`SkyResident::bake_step`] recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkyStep {
    /// Fan loop steps the recorded work may take at most (the budget's own measure).
    pub steps: u64,
    /// Region cells baked this frame (whole groups, some past a row's end).
    pub region_groups: u64,
    /// Whole-bake words baked this frame.
    pub words: u64,
    /// The whole bake finished this frame and its plane was copied over the live one.
    pub swapped: bool,
}

/// **The resident sky bake.** See the module header.
pub struct SkyResident {
    dims: (u32, u32, u32),
    wrap_z: bool,
    steps: Vec<[i32; 4]>,
    rays: [[u32; 4]; 17],
    /// Per rise `k` (rows over a face), the farthest `|dx|` and `|dz|` of any fan step at most
    /// `k` rows up.
    reach: Vec<(u32, u32)>,
    steps_buf: wgpu::Buffer,
    rays_buf: wgpu::Buffer,
    lut_buf: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    put_words: wgpu::ComputePipeline,
    put_rows: wgpu::ComputePipeline,
    /// Two `Params` records: the whole bake's at 0, the regions' at `slot`.
    params: wgpu::Buffer,
    slot: u64,
    /// The frame's region rows. Grows to the largest frame.
    rows_buf: wgpu::Buffer,
    /// Escaping rays of each cell of the frame: the regions' from 0, the whole bake's from
    /// [`MAX_CELLS`].
    masks: wgpu::Buffer,
    cast_words: wgpu::ComputePipeline,
    cast_rows: wgpu::ComputePipeline,
    /// The cost model at the top bound it was made for.
    costs: Option<(Option<u32>, PlaneCosts, Vec<u64>)>,
    /// The whole bake's next word, while one runs.
    whole: Option<u64>,
    back: Option<wgpu::TextureView>,
    terrain: wgpu::Buffer,
    groups: SkyGroups,
    regions: VecDeque<RegionRow>,
    max_groups: u32,
    /// Timestamps inside [`Self::bake_step`] (benches): [`STAMPS`] queries.
    stamps: Option<wgpu::QuerySet>,
}

/// Cast and put share a group. Only the terrain and growing rows buffer can change
/// under these bindings; the plane and Params offset select one of the three slots.
#[derive(Default)]
struct SkyGroups {
    live_rows: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    back_rows: Option<wgpu::BindGroup>,
    back_words: Option<wgpu::BindGroup>,
}

/// Timestamps [`SkyResident::bake_step`] writes when given a query set
/// ([`SkyResident::stamp_with`]): at its start, after the regions' work, after the whole bake's
/// work, and after the copy of a finished whole bake.
#[cfg_attr(not(test), allow(dead_code))]
pub const STAMPS: u32 = 4;

fn storage(gpu: &Gpu, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let b = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (bytes.len() as u64).max(16).next_multiple_of(4),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&b, 0, bytes);
    b
}

fn view(t: &wgpu::Texture) -> wgpu::TextureView {
    t.create_view(&Default::default())
}

impl SkyResident {
    /// The bake of `feed`'s world with the fan `tables` (SKY-PLANES' `FanSteps`, as the
    /// read-back bake takes them; `tables.wrap_z` must be the feed's). Nothing is queued: call
    /// [`Self::bake_whole`] after the load. Refused where the device lacks `R8Uint` storage
    /// ([`roof_storage_ok`]): the sky then stays on the read-back path.
    pub fn new(gpu: &Gpu, feed: &WorldFeed, tables: &SkyBakeTables<'_>) -> Result<Self> {
        if !roof_storage_ok(gpu) {
            bail!("this device has no R8Uint storage: the sky stays on the read-back bake");
        }
        let (_, h, _) = feed.dims;
        ensure!(tables.wrap_z == feed.wrap_z, "the fan's wrap is not the feed's");
        ensure!(tables.lut.len() == (1 << 17) / 4, "a byte for every escape mask");
        for &[first, len, _, _] in tables.rays {
            ensure!(u64::from(first) + u64::from(len) <= tables.steps.len() as u64, "a ray past the steps");
        }
        // The region boxes find a ray's samples in a run of rows by binary search.
        for (r, &[first, len, _, _]) in tables.rays.iter().enumerate() {
            let own = &tables.steps[first as usize..(first + len) as usize];
            ensure!(own.windows(2).all(|p| p[0][1] <= p[1][1]), "ray {r}'s steps do not climb");
        }
        let mut reach = vec![(0u32, 0u32); h as usize];
        for s in tables.steps {
            let k = s[1].max(0) as usize;
            if k < reach.len() {
                let r = &mut reach[k];
                *r = (r.0.max(s[0].unsigned_abs()), r.1.max(s[2].unsigned_abs()));
            }
        }
        for k in 1..reach.len() {
            reach[k] = (reach[k].0.max(reach[k - 1].0), reach[k].1.max(reach[k - 1].1));
        }
        let limits = gpu.device.limits();
        let slot = u64::from(limits.min_uniform_buffer_offset_alignment).max(PARAMS);
        gpu.validated("the resident sky", || {
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::COMPUTE, ty, count: None };
            let buf = |ty| wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None };
            let read = buf(wgpu::BufferBindingType::Storage { read_only: true });
            let layout = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("resident sky"),
                entries: &[
                    entry(0, wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(PARAMS),
                    }),
                    entry(1, read),
                    entry(2, read),
                    entry(3, read),
                    entry(4, read),
                    entry(5, read),
                    entry(6, wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::R8Uint,
                        view_dimension: wgpu::TextureViewDimension::D3,
                    }),
                    entry(7, buf(wgpu::BufferBindingType::Storage { read_only: false })),
                ],
            });
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("resident sky"),
                source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
            });
            let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("resident sky"),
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
            Ok(SkyResident {
                dims: feed.dims,
                wrap_z: feed.wrap_z,
                steps: tables.steps.to_vec(),
                rays: *tables.rays,
                reach,
                steps_buf: storage(gpu, "resident sky steps", bytemuck::cast_slice(tables.steps)),
                rays_buf: storage(gpu, "resident sky rays", bytemuck::cast_slice(tables.rays.as_slice())),
                lut_buf: storage(gpu, "resident sky lut", bytemuck::cast_slice(tables.lut)),
                cast_words: pipeline("cast_words"),
                put_words: pipeline("put_words"),
                cast_rows: pipeline("cast_rows"),
                put_rows: pipeline("put_rows"),
                masks: gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("resident sky masks"),
                    size: 2 * MAX_CELLS * 4,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                params: gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("resident sky params"),
                    size: slot + PARAMS,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                slot,
                rows_buf: storage(gpu, "resident sky rows", &[0; 4 * ROW as usize]),
                layout,
                costs: None,
                whole: None,
                back: None,
                terrain: feed.terrain.clone(),
                groups: SkyGroups::default(),
                regions: VecDeque::new(),
                max_groups: limits.max_compute_workgroups_per_dimension,
                stamps: None,
            })
        })
    }

    /// Start a whole bake (restart one that runs): every plane word into the back plane over
    /// the next frames, then copied over the live plane. Regions queued keep their turn.
    pub fn bake_whole(&mut self) {
        self.whole = Some(0);
    }

    /// Write [`STAMPS`] timestamps into `q` in each [`Self::bake_step`] that records work (a
    /// bench's split of a frame; the device needs `TIMESTAMP_QUERY_INSIDE_ENCODERS`).
    #[doc(hidden)]
    pub fn stamp_with(&mut self, q: Option<wgpu::QuerySet>) {
        self.stamps = q;
    }

    fn stamp(&self, encoder: &mut wgpu::CommandEncoder, i: u32) {
        if let Some(q) = &self.stamps {
            encoder.write_timestamp(q, i);
        }
    }

    /// Whether a whole bake runs.
    pub fn baking_whole(&self) -> bool {
        self.whole.is_some()
    }

    /// Nothing queued: no whole bake and no region rows.
    pub fn idle(&self) -> bool {
        self.whole.is_none() && self.regions.is_empty()
    }

    /// Region groups queued and not yet baked.
    pub fn region_groups(&self) -> u64 {
        self.regions.iter().map(|r| u64::from(r.groups - r.done)).sum()
    }

    /// Region cells queued and not yet baked (whole groups of 64).
    pub fn region_cells(&self) -> u64 {
        self.region_groups() * u64::from(GROUP)
    }

    /// The source box of `b`'s rows: `[bx0, bxlen, bz0, bzlen, lo, top]`.
    fn source(&self, b: &SkyBox) -> [u32; 6] {
        let (w, h, d) = self.dims;
        let top = b.top.min(h - 1);
        let xspan = b.x.end.saturating_sub(b.x.start).clamp(1, w);
        let zspan = b.z.end.saturating_sub(b.z.start).clamp(1, d);
        [b.x.start % w, xspan, b.z.start % d, zspan, b.lo.min(top), top]
    }

    /// The rows of `b`'s cone: plane rows `0..=top`, each widened by the reach of its rise. Every
    /// cell whose byte the box can change is in it (the boxes' merge prices boxes by it).
    fn cone(&self, b: &SkyBox) -> Vec<RegionRow> {
        let (w, _, d) = self.dims;
        let source = self.source(b);
        let [_, xspan, _, zspan, _, top] = source;
        (0..=top)
            .map(|y| {
                let foot = y.max(1) - 1;
                let (rx, rz) = self.reach[(top - foot) as usize];
                let xlen = (u64::from(xspan) + 2 * u64::from(rx)).min(u64::from(w)) as u32;
                let x0 = if xlen == w { 0 } else { ((i64::from(b.x.start) - i64::from(rx)).rem_euclid(i64::from(w))) as u32 };
                let (z0, zlen) = if self.wrap_z {
                    let zlen = (u64::from(zspan) + 2 * u64::from(rz)).min(u64::from(d)) as u32;
                    let z0 = if zlen == d { 0 } else { ((i64::from(b.z.start) - i64::from(rz)).rem_euclid(i64::from(d))) as u32 };
                    (z0, zlen)
                } else {
                    let z0 = b.z.start.min(d).saturating_sub(rz);
                    let z1 = (u64::from(b.z.start) + u64::from(zspan) + u64::from(rz)).min(u64::from(d)) as u32;
                    (z0, z1.saturating_sub(z0))
                };
                RegionRow::new(y, (x0, xlen), (z0, zlen), source)
            })
            .filter(|r| r.groups > 0)
            .collect()
    }

    /// Cells of `b`'s cone.
    #[doc(hidden)]
    pub fn cone_cells(&self, b: &SkyBox) -> u64 {
        self.cone(b).iter().map(|r| u64::from(r.xlen) * u64::from(r.zlen)).sum()
    }

    /// **The cells of `b`'s cone whose byte can change**, as boxes of plane rows: for each row
    /// at or under the box's top, the box itself where the row is one of its rows, and for each
    /// ray the cells one of whose samples in the box's rows (a straight run of steps, so within
    /// the box of its first and last) can lie in the box. A row's boxes are merged where one
    /// over both holds no more cells than the two.
    fn touched(&self, b: &SkyBox) -> Vec<RegionRow> {
        let (w, _, d) = self.dims;
        let source = self.source(b);
        let [_, xspan, _, zspan, lo, top] = source;
        let (bx, bz) = (i64::from(b.x.start), i64::from(b.z.start));
        let (bxl, bzl) = (i64::from(xspan), i64::from(zspan));
        // Unwrapped `[x0, x1) × [z0, z1)`.
        let area = |r: &[i64; 4]| (r[1] - r[0]) * (r[3] - r[2]);
        let mut out = Vec::new();
        let mut boxes: Vec<[i64; 4]> = Vec::with_capacity(RAYS as usize + 1);
        for y in 0..=top {
            boxes.clear();
            if y >= lo {
                boxes.push([bx, bx + bxl, bz, bz + bzl]);
            }
            let foot = i32::try_from(y.max(1) - 1).unwrap_or(i32::MAX);
            // The rises over the foot at which a sample lies in the box's rows.
            let (rlo, rhi) = ((lo as i32 - foot).max(0), top as i32 - foot);
            if rhi >= 1 {
                for &[first, len, _, _] in &self.rays {
                    let own = &self.steps[first as usize..(first + len) as usize];
                    let k0 = own.partition_point(|s| s[1] < rlo);
                    let k1 = own.partition_point(|s| s[1] <= rhi);
                    if k0 >= k1 {
                        continue;
                    }
                    let (a, e) = (own[k0], own[k1 - 1]);
                    let (xs, zs) = ((i64::from(a[0].min(e[0])), i64::from(a[0].max(e[0]))), (i64::from(a[2].min(e[2])), i64::from(a[2].max(e[2]))));
                    boxes.push([bx - xs.1, bx + bxl - xs.0, bz - zs.1, bz + bzl - zs.0]);
                }
            }
            let mut merged: Vec<[i64; 4]> = Vec::with_capacity(boxes.len());
            for r in &boxes {
                let fit = merged.iter_mut().find(|m| {
                    let u = [m[0].min(r[0]), m[1].max(r[1]), m[2].min(r[2]), m[3].max(r[3])];
                    area(&u) <= area(m) + area(r)
                });
                match fit {
                    Some(m) => *m = [m[0].min(r[0]), m[1].max(r[1]), m[2].min(r[2]), m[3].max(r[3])],
                    None => merged.push(*r),
                }
            }
            for r in &merged {
                let round = |a: i64, e: i64, n: u32| if e - a >= i64::from(n) { (0, n) } else { (a.rem_euclid(i64::from(n)) as u32, (e - a) as u32) };
                let z = if self.wrap_z {
                    round(r[2], r[3], d)
                } else {
                    let (a, e) = (r[2].max(0), r[3].min(i64::from(d)));
                    if e <= a {
                        continue;
                    }
                    (a as u32, (e - a) as u32)
                };
                out.push(RegionRow::new(y, round(r[0], r[1], w), z, source));
            }
        }
        out.retain(|r| r.groups > 0);
        out
    }

    /// Queue the re-bake of the cells of `b`'s cone whose byte can change into the live plane
    /// (and the back plane while a whole bake runs), baked over the next frames within their
    /// budgets.
    pub fn bake_region(&mut self, b: &SkyBox) {
        let rows = self.touched(b);
        self.regions.extend(rows);
    }

    /// The sky boxes of one [`WorldFeed::take_columns`]: [`SkyBoxes::All`] starts a whole bake;
    /// listed boxes are merged where one cone over both costs no more than the two, then queued
    /// as regions.
    pub fn bake_columns(&mut self, boxes: &SkyBoxes) {
        let list = match boxes {
            SkyBoxes::All => return self.bake_whole(),
            SkyBoxes::Listed(list) => list,
        };
        let mut merged: Vec<SkyBox> = Vec::new();
        for b in list {
            if let Some(last) = merged.last_mut() {
                let union = SkyBox {
                    x: last.x.start.min(b.x.start)..last.x.end.max(b.x.end),
                    z: last.z.start.min(b.z.start)..last.z.end.max(b.z.end),
                    top: last.top.max(b.top),
                    lo: last.lo.min(b.lo),
                };
                if self.cone_cells(&union) <= self.cone_cells(last) + self.cone_cells(b) {
                    *last = union;
                    continue;
                }
            }
            merged.push(b.clone());
        }
        for b in &merged {
            self.bake_region(b);
        }
    }

    /// The cost model at `top`, per plane row and the most of any z per row `y`.
    fn costs(&mut self, top: Option<u32>) -> &(Option<u32>, PlaneCosts, Vec<u64>) {
        if self.costs.as_ref().is_none_or(|c| c.0 != top) {
            let (_, h, d) = self.dims;
            let costs = PlaneCosts::new(self.dims, self.wrap_z, top, &self.steps, &self.rays);
            let mut row_max = vec![0u64; h as usize];
            for z in 0..d as usize {
                for (y, m) in row_max.iter_mut().enumerate() {
                    *m = (*m).max(costs.row(z * h as usize + y));
                }
            }
            self.costs = Some((top, costs, row_max));
        }
        self.costs.as_ref().expect("made above")
    }

    /// Workgroups for `groups`: a second grid dimension past the device's limit.
    fn grid(&self, groups: u64) -> (u32, u32) {
        let x = groups.min(u64::from(self.max_groups)).max(1);
        (x as u32, groups.div_ceil(x) as u32)
    }

    fn group(&self, gpu: &Gpu, slot: u64, target: &wgpu::TextureView) -> wgpu::BindGroup {
        gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("resident sky"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.params,
                        offset: slot,
                        size: wgpu::BufferSize::new(PARAMS),
                    }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: self.steps_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.rays_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: self.lut_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: self.terrain.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: self.rows_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(target) },
                wgpu::BindGroupEntry { binding: 7, resource: self.masks.as_entire_binding() },
            ],
        })
    }

    fn dispatch(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, groups: u64, depth: u32) {
        let (x, y) = self.grid(groups);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("resident sky"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(x, y, depth);
    }

    /// **One frame of the bake**, recorded into `encoder` after the frame's scatter: queued
    /// region rows first, then the whole bake's next words, together at most `budget` fan loop
    /// steps by the cost model (at least one region group, or one word, while any is left; at
    /// most [`MAX_CELLS`] cells of each), and the back plane copied over `plane` in the frame of
    /// the whole bake's last words. `plane` is the live sky plane: this world's dims, `R8Uint`,
    /// with [`SKY_USAGE`].
    #[allow(clippy::too_many_arguments)]
    pub fn bake_step(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        upload: &mut Upload<'_>,
        feed: &WorldFeed,
        plane: &wgpu::Texture,
        budget: u64,
    ) -> Result<SkyStep> {
        let (w, h, d) = self.dims;
        ensure!(feed.dims == self.dims && feed.wrap_z == self.wrap_z, "the feed is not this bake's world");
        ensure!(
            (plane.width(), plane.height(), plane.depth_or_array_layers()) == (w, h, d)
                && plane.format() == wgpu::TextureFormat::R8Uint
                && plane.usage().contains(SKY_USAGE),
            "the sky plane is not this world's {w}x{h}x{d} R8Uint with {SKY_USAGE:?}"
        );
        if self.terrain != feed.terrain {
            self.terrain = feed.terrain.clone();
            self.groups = SkyGroups::default();
        }
        if self.groups.live_rows.as_ref().is_some_and(|(v, _)| v.texture() != plane) {
            self.groups.live_rows = None;
        }
        let mut step = SkyStep::default();
        if self.idle() {
            return Ok(step);
        }
        self.stamp(encoder, 0);
        let budget = budget.max(1);
        let top = feed.solid_top();
        let wrap = u32::from(self.wrap_z);
        let top_word = top.map_or(-1, |t| t as i32) as u32;
        if self.whole.is_some() && self.back.is_none() {
            self.back = Some(view(&gpu.texture(
                "resident sky back plane",
                wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
                wgpu::TextureDimension::D3,
                wgpu::TextureFormat::R8Uint,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            )));
        }
        // Region rows first, within the budget.
        if !self.regions.is_empty() {
            let row_max = self.costs(top).2.clone();
            let cap = MAX_CELLS / u64::from(GROUP);
            let mut rows: Vec<[u32; 16]> = Vec::new();
            let mut groups = 0u64;
            for r in self.regions.iter_mut() {
                let per = u64::from(GROUP) * row_max[r.y as usize];
                let left = u64::from(r.groups - r.done);
                let fit = (budget.saturating_sub(step.steps) / per.max(1)).min(cap - groups);
                let take = if groups == 0 { fit.clamp(1, left) } else { fit.min(left) };
                if take == 0 {
                    break;
                }
                let [bx0, bxlen, bz0, bzlen, blo, btop] = r.source;
                rows.push([groups as u32, r.y, r.x0, r.xlen, r.z0, r.zlen, r.done, 0, bx0, bxlen, bz0, bzlen, blo, btop, 0, 0]);
                groups += take;
                r.done += take as u32;
                step.steps += take * per;
                if take < left {
                    break;
                }
            }
            while self.regions.front().is_some_and(|r| r.done == r.groups) {
                self.regions.pop_front();
            }
            let bytes: &[u8] = bytemuck::cast_slice(&rows);
            if bytes.len() as u64 > self.rows_buf.size() {
                self.rows_buf = gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("resident sky rows"),
                    size: (bytes.len() as u64).next_power_of_two(),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.groups = SkyGroups::default();
            }
            upload.bytes(encoder, &self.rows_buf, 0, bytes)?;
            let params = [w, h, d, top_word, 0, groups as u32, wrap, rows.len() as u32, 0, 0, 0, 0];
            upload.bytes(encoder, &self.params, self.slot, bytemuck::cast_slice(&params))?;
            encoder.clear_buffer(&self.masks, 0, Some(groups * u64::from(GROUP) * 4));
            if self.groups.live_rows.is_none() {
                let live = view(plane);
                let group = self.group(gpu, self.slot, &live);
                self.groups.live_rows = Some((live, group));
            }
            let (_, live) = self.groups.live_rows.as_ref().expect("bound above");
            self.dispatch(encoder, &self.cast_rows, live, groups, RAYS);
            self.dispatch(encoder, &self.put_rows, live, groups, 1);
            if let Some(back) = &self.back {
                if self.groups.back_rows.is_none() {
                    self.groups.back_rows = Some(self.group(gpu, self.slot, back));
                }
                self.dispatch(encoder, &self.put_rows, self.groups.back_rows.as_ref().expect("bound above"), groups, 1);
            }
            step.region_groups = groups;
        }
        self.stamp(encoder, 1);
        // The whole bake with what is left.
        if let Some(s) = self.whole
            && step.steps < budget
        {
            let left = budget - step.steps;
            let (e, cost, words, cells) = {
                let costs = &self.costs(top).1;
                let e = costs.next_end(s, left, MAX_CELLS / 4);
                (e, costs.cost(s, e), costs.words(), costs.cells())
            };
            let (c0, c1) = (s * 4, (e * 4).min(cells));
            let params = [w, h, d, top_word, c0 as u32, (c1 - c0) as u32, wrap, 0, MAX_CELLS as u32, 0, 0, 0];
            upload.bytes(encoder, &self.params, 0, bytemuck::cast_slice(&params))?;
            encoder.clear_buffer(&self.masks, MAX_CELLS * 4, Some((c1 - c0) * 4));
            let back = self.back.as_ref().expect("made above");
            let groups = (c1 - c0).div_ceil(u64::from(GROUP));
            if self.groups.back_words.is_none() {
                self.groups.back_words = Some(self.group(gpu, 0, back));
            }
            let words_group = self.groups.back_words.as_ref().expect("bound above");
            self.dispatch(encoder, &self.cast_words, words_group, groups, RAYS);
            self.dispatch(encoder, &self.put_words, words_group, groups, 1);
            step.steps += cost;
            step.words = e - s;
            self.stamp(encoder, 2);
            if e >= words {
                encoder.copy_texture_to_texture(
                    back.texture().as_image_copy(),
                    plane.as_image_copy(),
                    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
                );
                self.whole = None;
                self.groups.back_rows = None;
                self.groups.back_words = None;
                self.back = None;
                step.swapped = true;
            } else {
                self.whole = Some(e);
            }
        } else {
            self.stamp(encoder, 2);
        }
        self.stamp(encoder, 3);
        Ok(step)
    }

    /// An `R8Uint` sky plane read back in plane order (tests and tools; it waits on the GPU). It
    /// needs `COPY_SRC`.
    #[doc(hidden)]
    pub fn read_plane(&self, gpu: &Gpu, feed: &WorldFeed, plane: &wgpu::Texture) -> Result<Vec<u8>> {
        feed.read_texture(gpu, plane, 1)
    }
}
