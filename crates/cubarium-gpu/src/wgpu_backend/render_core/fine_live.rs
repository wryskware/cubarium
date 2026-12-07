//! FINE-RIG **Arm LIVE** in the fine pass (live voxelising; Wrysk's idea of 2026-10-10,
//! `design/backlog.md` §16), the GPU side of [`crate::fine_live`]: every frame the device skins
//! each LIVE instance's rigged mesh by its pose's bone rows (the rows Arm SKIN bends its voxels
//! by, from [`crate::fine_pose`]), voxelises the skinned triangles at the instance's level
//! voxel on a world-axis-aligned lattice (upright cubes: it moves voxel by voxel), colours each
//! voxel from the mesh, lists the open faces, and the fine pass draws them into the figures'
//! layers as it draws its own models (`shaders/rcore_fine_live_cs.wgsl`,
//! `shaders/rcore_fine_live.wgsl`).
//!
//! The fine pass ([`super::fine::FinePass`]) owns the choices: which instances draw LIVE (its
//! style, [`crate::fine::FineStyle`], with a switch cross-fading through the two layers), their
//! levels (SKIN's chain's: the same pick, voxel sizes and fades), their figure records (fade,
//! picking, highlight) and laps in view. This module turns its jobs (an instance at a level and
//! layer) into a face list and an indirect draw.
//!
//! - **Lattice**: voxel `i` of a level spans `[i size, (i + 1) size)` world voxels on each axis
//!   (every level lines up with the world's voxels; laps of the ring shift by whole voxels), boxed
//!   round the pose's conservative bound ([`crate::fine_live::pose_bound`]).
//! - **Mesh per level**: the coarsest of the rig's meshes whose mean edge is at most
//!   [`crate::frig::EDGE_PER_VOXEL`] of the level's voxel ([`Rig::mesh_for`]).
//! - **Room**: the skinned vertices' and the voxel bits' pools grow to what a frame's jobs need
//!   (a power of two); the voxel and face lists hold [`MAX_VOX`] and [`MAX_FACES`] (counted past
//!   that, [`LiveCounts`]).
#![forbid(unsafe_code)]

use std::sync::Arc;

use anyhow::{Result, ensure};

use super::super::Gpu;
use super::super::shader::{self, Specialization};
use super::super::voxel::VoxelRenderer;
use super::life;
use crate::voxel::VoxelParams;
use crate::fine_live::{Aabb, Lattice, Place, pose_bound};
use crate::frig::{Rig, Rows};

const CS: &str = include_str!("../../../shaders/rcore_fine_live_cs.wgsl");
const DRAW: &str = include_str!("../../../shaders/rcore_fine_live.wgsl");

/// The compute passes' WGSL (standalone).
pub fn live_compute_source() -> &'static str {
    CS
}

/// The draw's WGSL: `voxel.wgsl`, `rcore.wgsl` (regrouped as the life passes'), the shared
/// block, then `rcore_fine_live.wgsl`.
pub fn live_draw_source() -> Result<String> {
    let source = format!("{}\n{}\n{}\n{}", shader::compose("voxel.wgsl")?, life::regrouped(false), life::LIFE, DRAW);
    // FIGURE-WHY: a probe's edits (none unless `CUBARIUM_FIGURE_WHY` names one).
    super::figure_why::FigureWhy::get().edit_live(source)
}

/// The voxel list's and the face list's room (the shader's `LIVE_MAX_VOX`, `LIVE_MAX_FACES`).
pub const MAX_VOX: u32 = 1 << 21;
pub const MAX_FACES: u32 = 1 << 21;
/// Jobs a frame (a face names its job in 21 bits).
pub const MAX_JOBS: usize = 2048;
/// Bone rows a frame.
pub const MAX_ROWS: usize = 1 << 15;
/// The skinned vertices' and the bit words' most room a frame (each also held under the
/// device's storage binding limit), and the least they start at.
const MAX_SKINNED: u64 = 1 << 24;
const MAX_WORDS: u64 = 1 << 24;
const MIN_POOL: u64 = 1 << 16;
const TIMES: u32 = 6;

/// GPU ms of each compute pass, from the last frame the device stamped.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LiveTimes {
    pub skin: f64,
    pub bits: f64,
    pub compact: f64,
    pub colour: f64,
    pub faces: f64,
}

impl LiveTimes {
    /// Every pass, the skin included.
    pub fn total(&self) -> f64 {
        self.skin + self.bits + self.compact + self.colour + self.faces
    }
}

/// What the last frame's LIVE jobs held (on the CPU's side).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LiveStats {
    /// Jobs (instance levels and layers), and jobs left out (no room).
    pub jobs: u32,
    pub dropped: u32,
    /// Vertices skinned, triangles voxelised (twice: the bits, the colours), bit words, rows.
    pub vertices: u64,
    pub triangles: u64,
    pub words: u64,
    pub rows: u32,
    /// The arm's device buffers, bytes (the rig, the lists and the pools as grown).
    pub buffer_bytes: u64,
    /// How long the arm took to build on the frame it was first drawn, ms: the rig's upload and
    /// the buffers, and the pipelines too unless they were compiled ahead ([`LivePipelines`]).
    pub build_ms: f64,
    /// LIVE-WARM-2: the arm was made off the frame path ([`LiveArm`]), so `build_ms` was spent
    /// on a warm-up thread, not on a frame.
    pub off_frame: bool,
    pub times: Option<LiveTimes>,
}

/// The device's own counts of the last frame (read back on request).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LiveCounts {
    pub voxels: u32,
    pub faces: u32,
    pub voxels_past_room: u32,
    pub faces_past_room: u32,
    pub triangles_skipped: u32,
}

/// One job: the shader's `LiveJob`.
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct JobGpu {
    pub rows: [[f32; 4]; 3],
    pub origin: [f32; 4],
    pub dims: [u32; 4],
    pub mesh: [u32; 4],
    pub k: [u32; 4],
    pub bone: [u32; 4],
}

#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct VertGpu {
    pos: [f32; 4],
    info: [u32; 4],
}

#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct ComputePush {
    k: [u32; 4],
}

#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct DrawPush {
    k: [i32; 4],
    lap: [f32; 4],
}

fn rw_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

fn buffer(gpu: &Gpu, label: &str, bytes: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16).next_multiple_of(4),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
        mapped_at_creation: false,
    })
}

/// `bytes` of `buffer` read back (waits, off the frame path).
fn read(gpu: &Gpu, buffer: &wgpu::Buffer, bytes: u64) -> Result<Vec<u8>> {
    let bytes = bytes.max(4).next_multiple_of(4);
    let staging = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("live readback"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("live readback");
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, bytes);
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = staging.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait_off_frame(Some(submission), std::time::Duration::from_secs(30))?;
    let out = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("live readback: {e:?}"))?.to_vec();
    staging.unmap();
    Ok(out)
}

/// **The compute side**: the rig on the device, the frame's pools, and the passes that turn a
/// frame's jobs into a face list and its indirect draw.
pub struct LiveCompute {
    pipes: [wgpu::ComputePipeline; 6],
    layout0: wgpu::BindGroupLayout,
    group0: wgpu::BindGroup,
    group1: wgpu::BindGroup,
    verts: wgpu::Buffer,
    tris: wgpu::Buffer,
    rows: wgpu::Buffer,
    jobs: wgpu::Buffer,
    skinned: wgpu::Buffer,
    bits: wgpu::Buffer,
    base: wgpu::Buffer,
    vox: wgpu::Buffer,
    vox_colour: wgpu::Buffer,
    faces: wgpu::Buffer,
    counts: wgpu::Buffer,
    args: wgpu::Buffer,
    /// The pools' room: vertices, bit words; and the most the device binds.
    skinned_room: u64,
    words_room: u64,
    limit: [u64; 2],
    /// Per mesh: first vertex, vertices, first triangle, triangles; and its mean edge
    /// (metres, [`Rig::mean_edges`]: what a job's mesh is picked by, kept so no frame walks the
    /// triangles again).
    meshes: Vec<[u32; 4]>,
    edges: Vec<f32>,
    timing: super::super::timing::Timing,
    period: f64,
}

const SKIN: usize = 0;
const BITS: usize = 1;
const COMPACT: usize = 2;
const ARGS: usize = 3;
const COLOUR: usize = 4;
const FACES: usize = 5;

/// **LIVE's compute passes, compiled** (LIVE-WARM): their six pipelines and the layouts they
/// bind, apart from any rig or buffer, so they can compile off the frame path.
#[derive(Clone, Debug)]
pub struct LiveComputePipes {
    pipes: [wgpu::ComputePipeline; 6],
    layout0: wgpu::BindGroupLayout,
    layout1: wgpu::BindGroupLayout,
}

impl LiveComputePipes {
    /// Compile the six passes (`rcore_fine_live_cs.wgsl`) with the device's disk cache.
    pub fn build(gpu: &Gpu) -> Result<LiveComputePipes> {
        let layout0 = life::layout(gpu, "live compute", &(0..11).map(|b| rw_entry(b, b < 4)).collect::<Vec<_>>());
        let layout1 = life::layout(gpu, "live args", &[rw_entry(0, false)]);
        let pipes = gpu.validated("live compute", || {
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("live compute"),
                source: wgpu::ShaderSource::Wgsl(CS.into()),
            });
            let make = |entry: &str, with_args: bool| {
                let layouts: Vec<Option<&wgpu::BindGroupLayout>> = if with_args { vec![Some(&layout0), Some(&layout1)] } else { vec![Some(&layout0)] };
                let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: &layouts,
                    immediate_size: 16,
                });
                crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: gpu.disk_pipeline_cache(),
                })
            };
            Ok([make("liveSkin", false), make("liveBits", false), make("liveCompact", false), make("liveArgs", true), make("liveColour", false), make("liveFaces", false)])
        })?;
        Ok(LiveComputePipes { pipes, layout0, layout1 })
    }
}

impl LiveCompute {
    /// Compile the passes and upload `rig`'s meshes, their rest positions in world voxels of
    /// `unit_m` metres.
    pub fn new(gpu: &Gpu, rig: &Rig, unit_m: f32) -> Result<LiveCompute> {
        Self::with_pipes(gpu, &LiveComputePipes::build(gpu)?, rig, unit_m)
    }

    /// [`Self::new`] with the passes compiled already ([`LiveComputePipes::build`]): only the
    /// rig's upload and the buffers.
    pub fn with_pipes(gpu: &Gpu, compiled: &LiveComputePipes, rig: &Rig, unit_m: f32) -> Result<LiveCompute> {
        ensure!(unit_m > 0.0 && unit_m.is_finite(), "live: world voxel {unit_m}");
        ensure!(rig.bones.len() <= 256, "live: {} bones", rig.bones.len());
        let mut verts: Vec<VertGpu> = Vec::new();
        let mut tris: Vec<u32> = Vec::new();
        let mut meshes = Vec::new();
        for m in &rig.meshes {
            meshes.push([verts.len() as u32, m.positions.len() as u32, (tris.len() / 3) as u32, m.triangles.len() as u32]);
            let first = verts.len();
            verts.extend((0..m.positions.len()).map(|v| {
                let p = m.positions[v].map(|x| x / unit_m);
                VertGpu { pos: [p[0], p[1], p[2], 0.0], info: [u32::from_le_bytes(m.colours[v]), u32::from_le_bytes(m.joints[v]), u32::from_le_bytes(m.weights[v]), 0] }
            }));
            debug_assert_eq!(verts.len() - first, m.positions.len());
            tris.extend(m.triangles.iter().flatten());
        }
        ensure!(verts.len() < u32::MAX as usize / 2 && tris.len() < u32::MAX as usize / 2, "live: the rig is too large");
        let binding = u64::from(gpu.device.limits().max_storage_buffer_binding_size);
        ensure!(verts.len() as u64 * 32 <= binding && tris.len() as u64 * 4 <= binding, "live: the rig's meshes are past the device's storage binding");
        let limit = [(binding / 16).min(MAX_SKINNED), (binding / 4).min(MAX_WORDS)];
        let none = wgpu::BufferUsages::empty();
        let back = wgpu::BufferUsages::COPY_SRC;
        let verts_buf = buffer(gpu, "live vertices", (verts.len() * 32) as u64, none);
        let tris_buf = buffer(gpu, "live triangles", (tris.len() * 4) as u64, none);
        let rows = buffer(gpu, "live rows", (MAX_ROWS * 48) as u64, none);
        let jobs = buffer(gpu, "live jobs", (MAX_JOBS * std::mem::size_of::<JobGpu>()) as u64, none);
        let (skinned_room, words_room) = (MIN_POOL, MIN_POOL);
        let skinned = buffer(gpu, "live skinned", skinned_room * 16, none);
        let bits = buffer(gpu, "live bits", words_room * 4, none);
        let base = buffer(gpu, "live word slots", words_room * 4, none);
        let vox = buffer(gpu, "live voxels", u64::from(MAX_VOX) * 8, back);
        let vox_colour = buffer(gpu, "live voxel colours", u64::from(MAX_VOX) * 4, back);
        let faces = buffer(gpu, "live faces", u64::from(MAX_FACES) * 16, back);
        let counts = buffer(gpu, "live counts", 32, back);
        let args = buffer(gpu, "live args", 32, wgpu::BufferUsages::INDIRECT | back);
        if !verts.is_empty() {
            gpu.queue.write_buffer(&verts_buf, 0, bytemuck::cast_slice(&verts));
        }
        if !tris.is_empty() {
            gpu.queue.write_buffer(&tris_buf, 0, bytemuck::cast_slice(&tris));
        }
        let LiveComputePipes { pipes, layout0, layout1 } = compiled.clone();
        let group1 = life::group(gpu, "live args", &layout1, &[(0, args.as_entire_binding())]);
        let group0 = Self::group(gpu, &layout0, [&verts_buf, &tris_buf, &rows, &jobs, &skinned, &bits, &base, &vox, &vox_colour, &faces, &counts]);
        gpu.check_alive()?;
        Ok(LiveCompute {
            pipes,
            layout0,
            group0,
            group1,
            verts: verts_buf,
            tris: tris_buf,
            rows,
            jobs,
            skinned,
            bits,
            base,
            vox,
            vox_colour,
            faces,
            counts,
            args,
            skinned_room,
            words_room,
            limit,
            meshes,
            edges: rig.mean_edges(),
            timing: Default::default(),
            period: f64::from(gpu.queue.get_timestamp_period()) / 1e6,
        })
    }

    fn group(gpu: &Gpu, layout: &wgpu::BindGroupLayout, all: [&wgpu::Buffer; 11]) -> wgpu::BindGroup {
        life::group(gpu, "live compute", layout, &all.iter().enumerate().map(|(i, b)| (i as u32, b.as_entire_binding())).collect::<Vec<_>>())
    }

    /// The device bytes of every buffer it holds.
    pub fn bytes(&self) -> u64 {
        [&self.verts, &self.tris, &self.rows, &self.jobs, &self.skinned, &self.bits, &self.base, &self.vox, &self.vox_colour, &self.faces, &self.counts, &self.args]
            .iter()
            .map(|b| b.size())
            .sum()
    }

    /// The most skinned vertices and bit words a frame may take.
    pub fn limits(&self) -> [u64; 2] {
        self.limit
    }

    /// Grow the pools to hold `skinned` vertices and `words` bit words (a power of two).
    fn ensure_room(&mut self, gpu: &Gpu, skinned: u64, words: u64) {
        if skinned <= self.skinned_room && words <= self.words_room {
            return;
        }
        if skinned > self.skinned_room {
            self.skinned_room = skinned.next_power_of_two().min(self.limit[0]);
            self.skinned = buffer(gpu, "live skinned", self.skinned_room * 16, wgpu::BufferUsages::empty());
        }
        if words > self.words_room {
            self.words_room = words.next_power_of_two().min(self.limit[1]);
            self.bits = buffer(gpu, "live bits", self.words_room * 4, wgpu::BufferUsages::empty());
            self.base = buffer(gpu, "live word slots", self.words_room * 4, wgpu::BufferUsages::empty());
        }
        self.group0 = Self::group(gpu, &self.layout0, [
            &self.verts, &self.tris, &self.rows, &self.jobs, &self.skinned, &self.bits, &self.base, &self.vox, &self.vox_colour, &self.faces, &self.counts,
        ]);
    }

    /// **Make a frame's voxels**: `jobs` skinned by `rows`, voxelised, listed, coloured and
    /// their faces listed, in one submission of its own (not waited for). `skinned` and
    /// `words` are the pools the jobs take; `extent` the most vertices, triangles and bit words
    /// one job has.
    pub fn run(&mut self, gpu: &Gpu, jobs: &[JobGpu], rows: &[Rows], skinned: u64, words: u64, extent: [u32; 3]) -> Result<()> {
        ensure!(jobs.len() <= MAX_JOBS && rows.len() <= MAX_ROWS, "{} live jobs, {} rows", jobs.len(), rows.len());
        ensure!(skinned <= self.limit[0] && words <= self.limit[1], "live pools past the device's room: {skinned} vertices, {words} words");
        self.ensure_room(gpu, skinned, words);
        if !jobs.is_empty() {
            gpu.queue.write_buffer(&self.jobs, 0, bytemuck::cast_slice(jobs));
        }
        if !rows.is_empty() {
            gpu.queue.write_buffer(&self.rows, 0, bytemuck::cast_slice(rows));
        }
        let mut encoder = gpu.encoder("live voxels");
        let frame = self.timing.begin(gpu, TIMES);
        encoder.clear_buffer(&self.counts, 0, None);
        encoder.clear_buffer(&self.args, 0, None);
        if words > 0 {
            encoder.clear_buffer(&self.bits, 0, Some(words * 4));
        }
        let n = jobs.len() as u32;
        let wide = |count: u32| count.div_ceil(256).clamp(1, 65535);
        let push = |mode: u32| ComputePush { k: [n, mode, 0, 0] };
        let stamp = |encoder: &mut wgpu::CommandEncoder, i: u32| {
            if let Some(f) = &frame {
                f.stamp(encoder, i);
            }
        };
        stamp(&mut encoder, 0);
        let steps: [(usize, u32, u32); 6] = [(SKIN, extent[0], 1), (BITS, extent[1], 2), (COMPACT, extent[2], 3), (ARGS, 0, 3), (COLOUR, extent[1], 4), (FACES, 0, 5)];
        for (pipe, count, after) in steps {
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("live voxels"), timestamp_writes: None });
                pass.set_pipeline(&self.pipes[pipe]);
                pass.set_bind_group(0, &self.group0, &[]);
                if pipe == ARGS {
                    pass.set_bind_group(1, &self.group1, &[]);
                }
                pass.set_immediates(0, bytemuck::bytes_of(&push(0)));
                match pipe {
                    ARGS => pass.dispatch_workgroups(1, 1, 1),
                    FACES => pass.dispatch_workgroups_indirect(&self.args, 0),
                    _ if n > 0 => pass.dispatch_workgroups(wide(count), n, 1),
                    _ => {}
                }
            }
            if pipe != ARGS {
                stamp(&mut encoder, after);
            }
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("live draw args"), timestamp_writes: None });
            pass.set_pipeline(&self.pipes[ARGS]);
            pass.set_bind_group(0, &self.group0, &[]);
            pass.set_bind_group(1, &self.group1, &[]);
            pass.set_immediates(0, bytemuck::bytes_of(&push(1)));
            pass.dispatch_workgroups(1, 1, 1);
        }
        if let Some(f) = frame {
            self.timing.finish(&mut encoder, f);
        }
        gpu.queue.submit([encoder.finish()]);
        self.timing.retire();
        gpu.check_alive()
    }

    /// The passes' GPU times of the last frame the device stamped (after its submission ran).
    pub fn times(&self) -> Option<LiveTimes> {
        let t = self.timing.stamps()?;
        let ms = |a: usize, b: usize| t[b].wrapping_sub(t[a]) as f64 * self.period;
        Some(LiveTimes { skin: ms(0, 1), bits: ms(1, 2), compact: ms(2, 3), colour: ms(3, 4), faces: ms(4, 5) })
    }

    /// The device's counts of the last frame (waits).
    pub fn counts(&self, gpu: &Gpu) -> Result<LiveCounts> {
        let b = read(gpu, &self.counts, 32)?;
        let w = |i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
        Ok(LiveCounts { voxels: w(0), faces: w(1), voxels_past_room: w(2), faces_past_room: w(3), triangles_skipped: w(4) })
    }

    /// The last frame's listed voxels: (job, box coordinates, colour key), waits.
    pub fn voxels(&self, gpu: &Gpu) -> Result<Vec<(u32, [u32; 3], u32)>> {
        let n = u64::from(self.counts(gpu)?.voxels.min(MAX_VOX));
        let vox = read(gpu, &self.vox, n * 8)?;
        let colour = read(gpu, &self.vox_colour, n * 4)?;
        Ok((0..n as usize)
            .map(|i| {
                let p = u32::from_le_bytes(vox[8 * i..8 * i + 4].try_into().unwrap());
                let job = u32::from_le_bytes(vox[8 * i + 4..8 * i + 8].try_into().unwrap());
                let c = u32::from_le_bytes(colour[4 * i..4 * i + 4].try_into().unwrap());
                (job, [p & 1023, (p >> 10) & 1023, (p >> 20) & 1023], c)
            })
            .collect())
    }
}

/// **A frame's jobs**, as the fine pass adds them ([`LivePass::batch`]).
pub struct LiveBatch {
    pub jobs: Vec<JobGpu>,
    pub rows: Vec<Rows>,
    skinned: u64,
    words: u64,
    extent: [u32; 3],
    has_b: bool,
    stats: LiveStats,
}

impl LiveBatch {
    /// A pose's rows into the frame's list (`bones` of them: the rig's, the identity where
    /// `pose` has none, its rest); their first row, or `None` past the room.
    pub fn rows(&mut self, pose: &[Rows], bones: usize) -> Option<u32> {
        if self.rows.len() + bones > MAX_ROWS {
            return None;
        }
        let first = self.rows.len() as u32;
        self.rows.extend((0..bones).map(|k| pose.get(k).copied().unwrap_or(crate::frig::IDENTITY)));
        self.stats.rows += bones as u32;
        Some(first)
    }

    /// The job of one instance level: the rig's mesh for voxels of `size` world voxels (of
    /// `unit_m` metres), posed by rows `first..` of the list (bounded by `boxes_m`, the rig's
    /// bone boxes), placed at `place` (its anchor on the first lap), drawn into layer B
    /// (`layer_b`) or A on the laps of `laps` (bit `i`: lap `i` of the frame's), as figure
    /// record `fig` (the fine pass's numbering). `false` when the lattice or the pools have no
    /// room (counted dropped).
    #[allow(clippy::too_many_arguments)]
    pub fn job(&mut self, compute: &LiveCompute, rig: &Rig, boxes_m: &[Aabb], unit_m: f32, first: u32, place: &Place, size: f32, layer_b: bool, laps: u32, fig: u32) -> bool {
        let bones = rig.bones.len();
        let rows = &self.rows[first as usize..first as usize + bones];
        let Some(lat) = Lattice::round(&pose_bound(boxes_m, rows, unit_m), place, size) else {
            self.stats.dropped += 1;
            return false;
        };
        let m = compute.meshes[rig.mesh_pick(&compute.edges, size * unit_m)];
        let wpr = lat.dims[0].div_ceil(32);
        let words = u64::from(wpr) * u64::from(lat.dims[1]) * u64::from(lat.dims[2]);
        let lim = compute.limits();
        if self.jobs.len() >= MAX_JOBS || self.skinned + u64::from(m[1]) > lim[0] || self.words + words > lim[1] {
            self.stats.dropped += 1;
            return false;
        }
        let o = lat.origin();
        self.jobs.push(JobGpu {
            rows: lat.rows,
            origin: [o[0], o[1], o[2], size],
            dims: [lat.dims[0], lat.dims[1], lat.dims[2], wpr],
            mesh: m,
            k: [self.skinned as u32, self.words as u32, u32::from(layer_b) | (laps << 1), fig],
            bone: [3 * first, 0, 0, 0],
        });
        self.skinned += u64::from(m[1]);
        self.words += words;
        self.extent = [self.extent[0].max(m[1]), self.extent[1].max(m[3]), self.extent[2].max((words).min(u64::from(u32::MAX)) as u32)];
        self.has_b |= layer_b;
        self.stats.jobs += 1;
        self.stats.vertices += u64::from(m[1]);
        self.stats.triangles += u64::from(m[3]);
        self.stats.words = self.words;
        true
    }
}

/// This frame's LIVE draw, made by [`LivePass::finish`] and drawn by the fine pass.
pub(super) struct LiveFrame {
    pub(super) pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    args: wgpu::Buffer,
    /// The laps in view's shifts (x, z), in the fine pass's lap order (a job's lap bits).
    laps: Vec<(f32, f32)>,
    pub(super) has_b: bool,
    pub(super) any: bool,
}

impl LiveFrame {
    /// The faces of layer B (`b`) or A into an open layer pass, the fine figures numbered
    /// after the frame's `before` figure records.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, b: bool, world: &wgpu::BindGroup, cam: &wgpu::BindGroup, images: &wgpu::BindGroup, before: u32, origin: (u32, u32)) {
        if !self.any || (b && !self.has_b) {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(2, cam, &[]);
        pass.set_bind_group(3, images, &[]);
        for (i, &(dx, dz)) in self.laps.iter().enumerate().take(31) {
            let push = DrawPush { k: [before as i32, i32::from(b), 1 << i, 0], lap: [dx, origin.0 as f32, dz, origin.1 as f32] };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            pass.draw_indirect(&self.args, 16);
        }
    }
}

/// The arm inside the fine pass: its rig on the device, its compute and draw.
pub(super) struct LivePass {
    compute: LiveCompute,
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    pub(super) rig: Arc<Rig>,
    pub(super) boxes: Vec<Aabb>,
    pub(super) unit_m: f32,
    stats: LiveStats,
    build_ms: f64,
    off_frame: bool,
}

/// **LIVE-WARM-2: LIVE's arm, made off the frame path**: [`LivePipelines`] with the rig
/// uploaded and the arm's buffers made (~122 MiB for the frondgrazer rig), which cost 20 ms on
/// the first frame drawing LIVE (LIVE-WARM's proof, 2026-10-25). Made on a warm-up thread when
/// a switch to LIVE is first asked for (`cubarium::sink::gpu::warm::live_arm`), not before, so
/// a session that never draws LIVE holds none of it; handed to the fine pass
/// ([`super::RenderCore::set_fine_live_arm`]), which keeps drawing SKIN until it is here.
pub struct LiveArm {
    pass: LivePass,
    key: (u64, wgpu::BindGroupLayout, [bool; crate::wgpu_backend::shader::SPEC_IDS], bool),
}

impl LiveArm {
    /// Upload `rig` (world voxels of `unit_m` metres) and make the buffers, for `pipes`' world.
    /// Blocks for as long as that takes: off the frame path.
    pub fn build(gpu: &Gpu, pipes: &LivePipelines, rig: Arc<Rig>, unit_m: f32) -> Result<LiveArm> {
        let mut pass = LivePass::with_pipelines(gpu, pipes, rig, unit_m, std::time::Instant::now())?;
        pass.off_frame = true;
        pass.stats.off_frame = true;
        Ok(LiveArm { pass, key: pipes.key() })
    }

    /// Whether it draws `renderer`'s world on `gpu` ([`LivePipelines::fits`]).
    pub fn fits(&self, gpu: &Gpu, renderer: &VoxelRenderer) -> bool {
        self.key == LivePipelines::key_of(gpu, renderer)
    }

    /// How long its build took, ms (on the thread that made it).
    pub fn build_ms(&self) -> f64 {
        self.pass.build_ms
    }

    /// The device bytes of its buffers.
    pub fn bytes(&self) -> u64 {
        self.pass.bytes()
    }

    pub(super) fn into_pass(self) -> LivePass {
        self.pass
    }
}

/// **LIVE-WARM: the arm's pipelines, compiled ahead** of the first frame that draws LIVE:
/// its compute passes and its draw for one world layout and effect set, apart from any rig or
/// buffer. Built off the frame path (`cubarium::sink::gpu::warm::live_for`); the rig and the
/// buffers are added on a warm-up thread too once LIVE is asked for ([`LiveArm`],
/// LIVE-WARM-2), and the arm is handed to the fine pass
/// ([`super::RenderCore::set_fine_live_arm`]); until then a switch to LIVE keeps drawing SKIN
/// ([`crate::fine::style_to_show`]).
#[derive(Clone, Debug)]
pub struct LivePipelines {
    compute: LiveComputePipes,
    draw: wgpu::RenderPipeline,
    draw_layout: wgpu::BindGroupLayout,
    world_layout: wgpu::BindGroupLayout,
    spec: [bool; crate::wgpu_backend::shader::SPEC_IDS],
    wrap_z: bool,
    device: u64,
}

impl LivePipelines {
    /// Compile the arm for worlds of `world_layout` drawn with `params`' effects. Blocks for as
    /// long as the driver takes: off the frame path.
    pub fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, params: &VoxelParams) -> Result<LivePipelines> {
        use wgpu::TextureFormat as F;
        use wgpu::TextureSampleType as T;
        let compute = LiveComputePipes::build(gpu)?;
        let spec_bits = super::CorePipelines::spec_of(params);
        let spec = Specialization(spec_bits);
        let draw_layout = life::layout(gpu, "live draw data", &[life::storage_entry(0), life::storage_entry(1)]);
        let cam_layout = life::cam_layout(gpu);
        let images_layout = life::layout(gpu, "core animal images", &[life::texture_entry(16, T::Float { filterable: false }, false), life::texture_entry(29, T::Float { filterable: false }, false)]);
        let draw = gpu.validated("live draw pipeline", || {
            let source = live_draw_source()?;
            let constants = life::module_constants(&source, spec, params.wrap_z)?;
            let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("live draw"),
                source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
            });
            Ok(life::render_pipeline(
                gpu,
                "live draw layer",
                &[Some(world_layout), Some(&draw_layout), Some(&cam_layout), Some(&images_layout)],
                32,
                (&module, "rcLiveVert", &constants),
                (&module, "rcLiveFrag", &constants),
                &[life::plain(F::Rgba16Float), life::plain(F::R32Uint), life::plain(F::Rgba16Float)],
                true,
                life::FIG_SAMPLES,
            ))
        })?;
        gpu.check_alive()?;
        Ok(LivePipelines { compute, draw, draw_layout, world_layout: world_layout.clone(), spec: spec_bits, wrap_z: params.wrap_z, device: gpu.id() })
    }

    /// Whether these draw `renderer`'s world on `gpu` (its device, world layout, effect
    /// switches and wrap).
    pub fn fits(&self, gpu: &Gpu, renderer: &VoxelRenderer) -> bool {
        let p = renderer.params();
        self.device == gpu.id() && self.world_layout == *renderer.world_layout() && self.spec == super::CorePipelines::spec_of(&p) && self.wrap_z == p.wrap_z
    }

    /// The key a store keeps them by: device, world layout, effect switches, wrap.
    pub fn key(&self) -> (u64, wgpu::BindGroupLayout, [bool; crate::wgpu_backend::shader::SPEC_IDS], bool) {
        (self.device, self.world_layout.clone(), self.spec, self.wrap_z)
    }

    /// [`Self::key`] of the pipelines `renderer`'s world on `gpu` needs.
    pub fn key_of(gpu: &Gpu, renderer: &VoxelRenderer) -> (u64, wgpu::BindGroupLayout, [bool; crate::wgpu_backend::shader::SPEC_IDS], bool) {
        let p = renderer.params();
        (gpu.id(), renderer.world_layout().clone(), super::CorePipelines::spec_of(&p), p.wrap_z)
    }
}

impl LivePass {
    /// Compile the arm for `renderer`'s world and upload `rig` (world voxels of `unit_m` metres).
    pub(super) fn new(gpu: &Gpu, renderer: &VoxelRenderer, rig: Arc<Rig>, unit_m: f32) -> Result<LivePass> {
        let began = std::time::Instant::now();
        let pipes = LivePipelines::build(gpu, renderer.world_layout(), &renderer.params())?;
        Self::with_pipelines(gpu, &pipes, rig, unit_m, began)
    }

    /// The arm from pipelines compiled ahead ([`LivePipelines`]): `rig`'s upload and the
    /// buffers alone. `began` is when the build's time ([`LiveStats::build_ms`]) starts.
    pub(super) fn with_pipelines(gpu: &Gpu, pipes: &LivePipelines, rig: Arc<Rig>, unit_m: f32, began: std::time::Instant) -> Result<LivePass> {
        let compute = LiveCompute::with_pipes(gpu, &pipes.compute, &rig, unit_m)?;
        let pipeline = pipes.draw.clone();
        let group = life::group(gpu, "live draw data", &pipes.draw_layout, &[(0, compute.faces.as_entire_binding()), (1, compute.jobs.as_entire_binding())]);
        let boxes = rig.bone_boxes();
        let build_ms = began.elapsed().as_secs_f64() * 1e3;
        let stats = LiveStats { buffer_bytes: compute.bytes(), build_ms, ..LiveStats::default() };
        Ok(LivePass { compute, pipeline, group, rig, boxes, unit_m, stats, build_ms, off_frame: false })
    }

    /// An empty frame of jobs.
    pub(super) fn batch(&self) -> LiveBatch {
        LiveBatch { jobs: Vec::new(), rows: Vec::new(), skinned: 0, words: 0, extent: [0; 3], has_b: false, stats: LiveStats::default() }
    }

    /// One instance level into `batch` ([`LiveBatch::job`] with this arm's rig).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn job(&self, batch: &mut LiveBatch, first: u32, place: &Place, size: f32, layer_b: bool, laps: u32, fig: u32) -> bool {
        batch.job(&self.compute, &self.rig, &self.boxes, self.unit_m, first, place, size, layer_b, laps, fig)
    }

    /// Make `batch`'s voxels and this frame's draw over the laps `laps` (shifts, the jobs' lap
    /// bits' order).
    pub(super) fn finish(&mut self, gpu: &Gpu, batch: LiveBatch, laps: Vec<(f32, f32)>) -> Result<LiveFrame> {
        let any = !batch.jobs.is_empty();
        if any {
            self.compute.run(gpu, &batch.jobs, &batch.rows, batch.skinned, batch.words, batch.extent)?;
        }
        self.stats = LiveStats { buffer_bytes: self.compute.bytes(), build_ms: self.build_ms, off_frame: self.off_frame, ..batch.stats };
        Ok(LiveFrame { pipeline: self.pipeline.clone(), group: self.group.clone(), args: self.compute.args.clone(), laps, has_b: batch.has_b, any })
    }

    pub(super) fn bytes(&self) -> u64 {
        self.compute.bytes()
    }

    pub(super) fn counts(&self, gpu: &Gpu) -> Result<LiveCounts> {
        self.compute.counts(gpu)
    }

    pub(super) fn stats(&self) -> LiveStats {
        LiveStats { times: self.compute.times(), ..self.stats }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fine_live::{open_faces, voxelise_pose};
    use crate::frig::bending_cylinder;

    #[test]
    fn the_live_shaders_validate() {
        let check = |source: &str| {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        };
        check(live_compute_source());
        check(&live_draw_source().unwrap());
        // The room the CPU plans by is the shader's.
        assert!(CS.contains(&format!("LIVE_MAX_VOX: u32 = {MAX_VOX}u")) && CS.contains(&format!("LIVE_MAX_FACES: u32 = {MAX_FACES}u")));
        assert!(CS.contains(&format!("LIVE_MAX_TRI_VOXELS: u32 = {}u", crate::fine_live::MAX_TRI_VOXELS)));
        assert_eq!(std::mem::size_of::<JobGpu>(), 8 * 16);
    }

    /// GPU (through labd on the 5090; skipped where no device opens): the device's voxels of the
    /// bent two-bone cylinder are the CPU reference's, every one coloured, and its faces the
    /// reference's open faces.
    #[test]
    fn the_device_voxelises_the_bent_cylinder_as_the_reference_does() {
        let gpu = match Gpu::open() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return;
            }
        };
        let unit = 0.125;
        let rig = bending_cylinder(0.1, 0.5, 0.06, std::f32::consts::FRAC_PI_2, 48, 1.0 / 64.0);
        let boxes = rig.bone_boxes();
        let mut live = LiveCompute::new(&gpu, &rig, unit).unwrap();
        let place = Place::upright([10.3, 2.0, 7.7], 1.1);
        let mut batch = LiveBatch { jobs: Vec::new(), rows: Vec::new(), skinned: 0, words: 0, extent: [0; 3], has_b: false, stats: LiveStats::default() };
        let walk = rig.clip("walk").unwrap();
        let mut cpu = Vec::new();
        // Bent (0.5 s), part way (0.27 s) and at rest, at two voxel sizes.
        for (t, size) in [(0.5, 0.125), (0.27, 0.125), (0.0, 0.25)] {
            let rows = walk.rows_at(t, rig.bones.len(), unit);
            let first = batch.rows(&rows, rig.bones.len()).unwrap();
            assert!(batch.job(&live, &rig, &boxes, unit, first, &place, size, false, 1, 0));
            cpu.push(voxelise_pose(&rig, &boxes, 0, &rows, unit, &place, size).unwrap());
        }
        live.run(&gpu, &batch.jobs, &batch.rows, batch.skinned, batch.words, batch.extent).unwrap();
        let got = live.voxels(&gpu).unwrap();
        let counts = live.counts(&gpu).unwrap();
        assert_eq!((counts.voxels_past_room, counts.faces_past_room, counts.triangles_skipped), (0, 0, 0));
        let mut want_faces = 0;
        for (i, (lat, set)) in cpu.iter().enumerate() {
            let mut gpu_set = vec![false; lat.len()];
            for (_, p, c) in got.iter().filter(|v| v.0 == i as u32) {
                assert!(*c != 0, "job {i}: a voxel with no colour");
                gpu_set[lat.index(p.map(|v| v as i32)).unwrap()] = true;
            }
            let n = set.iter().filter(|&&s| s).count();
            let differ = set.iter().zip(&gpu_set).filter(|(a, b)| a != b).count();
            // Float rounding may tip a voxel the surface only grazes.
            assert!(differ * 1000 <= n, "job {i}: {differ} of {n} voxels differ from the reference");
            want_faces += open_faces(lat, set);
        }
        let faces = counts.faces as usize;
        assert!(faces.abs_diff(want_faces) * 100 <= want_faces, "{faces} faces, the reference {want_faces}");
    }
}
