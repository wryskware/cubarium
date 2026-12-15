//! RC-LIFE: the animals and plants in the render core (Wrysk, 2026-10-19, roadmap §8 Q9:
//! carry today's look over). Today's figures and plant pass, rastered from the free camera
//! over the core's picture, from the same per-animal and per-plant feeds as the walk's
//! passes ([`VoxelRenderer::set_figures`], the plant list the pack stages):
//!
//! - **plants** (`shaders/rcore_plant.wgsl`), when the renderer draws plants as models: a
//!   visibility layer at the plant pass's own supersample, then a full-screen shade over
//!   the core's colour that also writes the occluder the animals test against;
//! - **animals** (`shaders/rcore_figure.wgsl`): every figure's model cubes into two 4x
//!   multisampled layers (tile A, and a cross-fade's tile B), then a composite over the core's
//!   colour. Their sun shadows are today's: the walk's figure sun map, which the core's sun
//!   march reads (`figureShades`), drawn with the walk's frame.
//!
//! The ring: each pass draws every lap of the ring the view's rays cross ([`laps`]).
#![forbid(unsafe_code)]

#[path = "raster_sun.rs"]
pub(crate) mod raster_sun;
#[path = "fine_hw_sun.rs"]
pub(crate) mod fine_hw_sun;
#[path = "shadow_tiles.rs"]
pub(crate) mod shadow_tiles;
#[path = "plant_far.rs"]
pub mod plant_far;

use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, ensure};

use super::super::{Gpu, job_room};
use super::super::shader::{self, Specialization};
use super::super::voxel::VoxelRenderer;
use super::CoreView;
use crate::figures;
use crate::plants;
use crate::wgpu_backend::life_feed::{CullPipelines, LifeCull, LifeDraw, LifeFeed};

/// Samples a pixel of the animals' layers.
pub const FIG_SAMPLES: u32 = 4;
/// How far behind the occluder (voxels) an animal's or a plant's fragment still counts: a
/// body's feet stand on the ground they are level with (`figures::DEPTH_BIAS`).
pub const BIAS: f32 = figures::DEPTH_BIAS;
/// The block: the view's (`life_block`, 128 bytes), then RC-LOD's row (`LifeCam::lod`), then
/// HORIZON's bend (`LifeCam::bend`), then PLANT-MV's last picture's view-projection, its bend and
/// two rows of facts (`LifeCam::prevViewProj`, `bendPrev`, `motion`, `shift`).
const LIFE_BYTES: u64 = 64 + 6 * 16 + 64 + 3 * 16;
/// Where RC-LOD's row, the bend and PLANT-MV's rows start in the block.
const LIFE_LOD_AT: u64 = 128;
const LIFE_BEND_AT: u64 = 144;
const LIFE_MOTION_AT: u64 = 160;

// The visibility key reserves 13 low bits for the original texel word, leaving
// room for every capped cell index + the zero sentinel, including S up to 64.
const _: () = assert!(plants::MAX_PLANT_CELLS < (1 << (32 - 13)));
const _: () = assert!(plants::MAX_PX_PER_VOXEL <= 64);

pub(super) const LIFE: &str = include_str!("../../../shaders/rcore_life.wgsl");
const FIGURE: &str = include_str!("../../../shaders/rcore_figure.wgsl");
/// SENSOR: the animal passes' record for the sensor view (its layout, then the record),
/// composed after [`LIFE`] into the figure and fine modules.
pub(super) const SENSOR_RECORD: &str = concat!(include_str!("../../../shaders/rcore_sensor_layout.wgsl"), "\n",
    include_str!("../../../shaders/rcore_sensor_record.wgsl"));
const PLANT: &str = include_str!("../../../shaders/rcore_plant.wgsl");
/// RF-W5-COLOUR: the visibility sample's words (also in `life_feed::probe_shown_cells`).
const PLANT_ID: &str = include_str!("../../../shaders/rcore_plant_id.wgsl");
/// FAR-COVER-2: the far blocks' draw, after the feed's cells.
const PLANT_FAR: &str = include_str!("../../../shaders/rcore_plant_far.wgsl");
/// FINE-PLANTS-3: a grown plant's samples lit in the plant shade.
const PLANT_FINE: &str = include_str!("../../../shaders/rcore_plant_fine.wgsl");
// `rcore_plant.wgsl`'s PLANT_HAND_AT and `rcore_plant_fine.wgsl`'s PF_MAX_ENTRIES.
const _: () = assert!(super::fine_sun::HAND_AT == 16448 && super::fine::PLANT_ENTRIES == 16384);

/// `rcore.wgsl` for a pass beside the core's: its camera in group 2, its outputs in group 3.
pub(super) fn regrouped(plant_pass: bool) -> String {
    let core = super::strip_imports(include_str!("../../../shaders/rcore.wgsl"))
        .replace("@group(2)", "@group(9)")
        .replace("@group(1)", "@group(2)")
        .replace("@group(9)", "@group(3)");
    // RC-WATER's functions, which the walk's hooks call (no bindings of their own).
    let core = format!("{core}\n{}", super::strip_imports(include_str!("../../../shaders/rcore_water.wgsl")));
    let core = if super::super::mesh_core::vine_feedback() {
        core.replace("const RC_VINE_FEEDBACK = false;", "const RC_VINE_FEEDBACK = true;")
    } else { core };
    // Keep the original benchmark controls on the same raster pipeline. Only
    // the projected-bounds candidates can discard the fallback and its channel.
    let core = if !super::super::mesh_core::masked_vines() || super::super::mesh_core::compare_vine_depth() {
        core.replace("const RC_FIGURE_WALK = false;", "const RC_FIGURE_WALK = true;")
    } else { core };
    if plant_pass {
        core.replace("const PLANT_PASS = false;", "const PLANT_PASS = true;")
    } else {
        super::super::mesh_core::enable_shade_read_counts(core)
    }
}

fn occluder_format() -> wgpu::TextureFormat {
    if super::super::mesh_core::masked_vines() && !super::super::mesh_core::compare_vine_depth() {
        wgpu::TextureFormat::R32Float
    } else {
        wgpu::TextureFormat::Rg32Float
    }
}

/// The animals' WGSL: `voxel.wgsl`, `rcore.wgsl` (regrouped), the shared block, SENSOR's
/// record (`rcore_sensor_record.wgsl`), `figure.wgsl`, then `rcore_figure.wgsl`.
pub fn figure_source() -> Result<String> {
    let source = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        shader::compose("voxel.wgsl")?,
        regrouped(false),
        LIFE,
        SENSOR_RECORD,
        shader::compose("figure.wgsl")?,
        FIGURE
    );
    // FIGURE-WHY: a probe's edits (none unless `CUBARIUM_FIGURE_WHY` names one).
    super::figure_why::FigureWhy::get().edit_figure(source)
}

/// The plants' WGSL: `voxel.wgsl`, `rcore.wgsl` (regrouped, as the plant pass), the shared
/// block, `plant.wgsl`, then `rcore_plant.wgsl` (today's stamped cells).
pub fn plant_source() -> Result<String> {
    plant_source_for(false)
}

/// [`plant_source`] for a renderer with `FEED_LIFE` (`feed_life`): then `rcore_plant.wgsl`
/// takes its cells from the GPU expansion (`life_rows.wgsl` and `rcore_plant_feed.wgsl`
/// after it, their bindings in group 1: [`plant_data_entries`]).
pub fn plant_source_for(feed_life: bool) -> Result<String> {
    let cells = if feed_life {
        format!("{}\n{}", include_str!("../../../shaders/life_rows.wgsl"), include_str!("../../../shaders/rcore_plant_feed.wgsl"))
    } else {
        include_str!("../../../shaders/rcore_plant_stamped.wgsl").to_owned()
    };
    let source = format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        shader::compose("voxel.wgsl")?,
        regrouped(true),
        LIFE,
        shader::compose("plant.wgsl")?,
        PLANT_ID,
        PLANT,
        PLANT_FINE,
        cells
    );
    // PLANT-WHY: a probe's edits (none unless `CUBARIUM_PLANT_WHY` names one).
    let mut source = super::plant_why::PlantWhy::get().edit_plant(source)?;
    if feed_life {
        source.push('\n');
        source.push_str(PLANT_FAR);
    }
    Ok(source)
}

/// The laps of the ring (`k`: x in `k W .. (k + 1) W`) whose cells the view's rays can meet
/// within `margin` voxels, for a world `w x h x d`: the mesh raster's own lap law
/// ([`super::super::mesh_core::laps`], exact over the view's frustum and the world's slab), so
/// the animals and plants are drawn on every lap the terrain is (RC-LOD). `_size` is kept for
/// the callers'; the frustum does not depend on it.
pub fn laps(view: &CoreView, _size: (u32, u32), (w, h, d): (u32, u32, u32), margin: f32) -> std::ops::Range<i32> {
    super::super::mesh_core::laps(view, [w as f32, h as f32, d as f32], margin)
}

/// SENSOR-TRIM-2: of the drawn `laps` (x, z), the one on which a point at `pos` lies nearest
/// `eye`, in a world `(wf, df)` (width, depth) wide that wraps in x (and in z when `wrap_z`), as
/// [`Life::tile_laps`] places it; `None` with no lap.
pub(super) fn nearest_lap(laps: &[(i32, i32)], pos: [f32; 3], eye: [f32; 3], (wf, df): (f32, f32), wrap_z: bool) -> Option<(i32, i32)> {
    let x0 = pos[0] - wf * (pos[0] / wf).floor();
    let z0 = if wrap_z { pos[2] - df * (pos[2] / df).floor() } else { pos[2] };
    laps.iter().copied().min_by(|a, b| {
        let far = |&(lap, lap_z): &(i32, i32)| {
            let (dx, dz) = (x0 + lap as f32 * wf - eye[0], z0 + lap_z as f32 * df - eye[2]);
            dx * dx + dz * dz
        };
        far(a).total_cmp(&far(b))
    })
}

/// The lap pairs `(x lap, z lap)` the life passes draw ([`super::super::mesh_core::Laps::for_life`]):
/// on a ring [`laps`]' with z lap 0; on a torus (WRAP-RENDER) both ways, under the ≥ 1 px rule.
pub fn life_laps(view: &CoreView, (w, h, d): (u32, u32, u32), wrap_z: bool, margin: f32) -> Vec<(i32, i32)> {
    let dims = [w as f32, h as f32, d as f32];
    super::super::mesh_core::laps_2d(view, dims, wrap_z, margin).for_life(view, dims, wrap_z, margin)
}

/// The view's camera block for the passes (`rcore_life.wgsl`'s `LifeCam`).
fn life_block(view: &CoreView, world_w: u32, size: (u32, u32)) -> Vec<u8> {
    let m = view.view_proj;
    let row = |r: usize| [m[0][r], m[1][r], m[2][r], m[3][r]];
    let parallel = m[0][3] == 0.0 && m[1][3] == 0.0 && m[2][3] == 0.0;
    let reach = view.rays.reach;
    let (depth_row, eye, ndc) = if parallel {
        let r2 = row(2).map(|v| v * reach);
        let d = view.rays.dir;
        (r2, [d[0], d[1], d[2], 0.0], [0.0, 0.0, 0.0, reach])
    } else {
        // clip z = a w + b with w the view depth: a from the largest of w's terms.
        let (r2, r3) = (row(2), row(3));
        let i = (0..3).max_by(|&a, &b| r3[a].abs().total_cmp(&r3[b].abs())).unwrap();
        let a = r2[i] / r3[i];
        let b = r2[3] - a * r3[3];
        let e = view.rays.origin;
        (r3, [e[0], e[1], e[2], 1.0], [1.0, a, b, reach])
    };
    let mut out = Vec::with_capacity(LIFE_BYTES as usize);
    for col in m {
        for v in col {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    for v in depth_row
        .into_iter()
        .chain(eye)
        .chain([world_w as f32, BIAS, size.0 as f32, size.1 as f32])
        .chain(ndc)
    {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// The stages the life passes' groups are seen by (FAR-512: the plant shade's split runs two
/// compute passes over them).
const STAGES: wgpu::ShaderStages = wgpu::ShaderStages::VERTEX_FRAGMENT.union(wgpu::ShaderStages::COMPUTE);

pub(super) fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn figure_data_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    layout(gpu, "figure data", &(0..5).map(|binding| {
        let mut entry = storage_entry(binding);
        if matches!(binding, 0 | 1 | 4) {
            entry.visibility |= wgpu::ShaderStages::COMPUTE;
        }
        entry
    }).collect::<Vec<_>>())
}

pub(super) fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType, multisampled: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: STAGES,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        },
        count: None,
    }
}

fn brick_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: STAGES,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        count: None,
    }
}

fn surface_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::Rgba32Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

pub(super) fn layout(gpu: &Gpu, label: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> wgpu::BindGroupLayout {
    gpu.cached_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
}

pub(super) fn group(gpu: &Gpu, label: &str, layout: &wgpu::BindGroupLayout, resources: &[(u32, wgpu::BindingResource<'_>)]) -> wgpu::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding: *binding,
            resource: resource.clone(),
        })
        .collect();
    gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &entries,
    })
}

/// The life passes' camera group (group 2): the core's camera, bricks and sky fan, the life
/// block, FAR-512's plant counters.
pub(super) fn cam_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: STAGES,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    layout(gpu, "core life camera", &[
        uniform_entry(0),
        brick_entry(1),
        brick_entry(2),
        uniform_entry(3),
        super::skycut::layout_entry(STAGES),
        crate::wgpu_backend::work_count::layout_entry(5, wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE)),
        super::fine_sun::layout_entry(STAGES),
    ])
}

/// The plant passes' group 1 as `stages` see it: the cells and the tips; under `FEED_LIFE`
/// (`feed_life`) also each cell's key and previous key, the rows and `rowOf` (storage) and
/// the draw's parameters (uniform, binding 6): [`crate::wgpu_backend::life_feed::LifeDraw`].
fn plant_data_entries(feed_life: bool, stages: wgpu::ShaderStages) -> Vec<wgpu::BindGroupLayoutEntry> {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: stages,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let read = wgpu::BufferBindingType::Storage { read_only: true };
    let storage = if feed_life { 6 } else { 2 };
    let mut out: Vec<_> = (0..storage).map(|b| entry(b, read)).collect();
    if feed_life {
        out.push(entry(6, wgpu::BufferBindingType::Uniform));
        // RF-SWITCH: the cull's list (`LifeCull`).
        out.push(entry(7, read));
    }
    out
}

fn plant_data_layout(gpu: &Gpu, feed_life: bool) -> wgpu::BindGroupLayout {
    if feed_life {
        return layout(gpu, "plant data (life feed)", &plant_data_entries(true, STAGES));
    }
    layout(gpu, "plant data", &[storage_entry(0), storage_entry(1)])
}

/// FAR-512: the plant data (cells, tips) as the split shade's compute passes see it (the
/// walk's own group is the render passes' alone).
fn plant_data_compute_layout(gpu: &Gpu, feed_life: bool) -> wgpu::BindGroupLayout {
    layout(gpu, "plant data (compute)", &plant_data_entries(feed_life, wgpu::ShaderStages::COMPUTE))
}

fn plant_image_entries() -> Vec<wgpu::BindGroupLayoutEntry> {
    use wgpu::TextureSampleType as T;
    let rw = wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE);
    vec![
        texture_entry(16, T::Uint, false),
        texture_entry(17, T::Float { filterable: false }, false),
        surface_entry(18),
        crate::wgpu_backend::work_count::layout_entry(19, rw),
        // PLANT-MV: the velocity target (`rcore_plant.wgsl`'s `plantVelocity`; a texel when off).
        wgpu::BindGroupLayoutEntry {
            binding: PLANT_MOTION,
            visibility: rw,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::R32Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
        // FINE-PLANTS-6: each pixel's first job, an image (`rcore_plant.wgsl`'s `plantJobBase`).
        wgpu::BindGroupLayoutEntry {
            binding: 20,
            visibility: rw,
            ty: wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::ReadWrite,
                format: wgpu::TextureFormat::R32Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        },
        // FINE-PLANTS-3: the fine pass's entries, faces and palette (`rcore_plant_fine.wgsl`;
        // FINE-PLANTS-6: its one arena, `fine::entry_slots`).
        fine_entry(40, rw),
    ]
}

fn fine_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

/// FAR-512: a compute pass of the plant passes' module (the split shade's plan and jobs).
fn compute_pipeline(
    gpu: &Gpu,
    label: &str,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    module: &wgpu::ShaderModule,
    entry: &str,
    constants: &[(&str, f64)],
) -> wgpu::ComputePipeline {
    let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size: 64,
    });
    crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        module,
        entry_point: Some(entry),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            ..Default::default()
        },
        cache: gpu.disk_pipeline_cache(),
    })
}

/// FAR-512: the split plant shade's buffers (`rcore_plant.wgsl` `plantJobs`): the head and the
/// jobs, each pixel's first job, and the head copied out as the job pass's indirect arguments.
/// A pixel whose jobs find no room lights them in the shade.
struct PlantJobBuffers {
    jobs: wgpu::Buffer,
    /// FINE-PLANTS-6: each pixel's first job + 1 (an image; the view is bound).
    _base: wgpu::Texture,
    base: wgpu::TextureView,
    args: wgpu::Buffer,
}

/// RF-PLANT-COST: the most jobs a pixel has room for. A pixel lights at most one texel a
/// sample: at 2 x 2 samples, up to 4. A forest filling the screen lights about 1.9 a pixel
/// near (World 5's bench view: 15.4 M at 3840 x 2160) and close to 4 far, where a texel is
/// under a pixel. With room for one, every pixel past it lit its texels in the full-screen
/// shade itself, its warp waiting on its slowest pixel (11 of the plant pass's 16 ms near).
///
/// A full queue takes 506 MiB at four samples and 4K. The automatic queue follows
/// demand up to that bound. The free camera can also pin a smaller queue on a fault.
pub(super) const PLANT_JOB_ROOM_MAX: u64 = 4;
/// A job's bytes (`rcore_plant.wgsl`'s `PlantJob`).
const PLANT_JOB_BYTES: u64 = 16;

/// RF-PLANT-COST: the jobs a pixel has room for at `aa` x `aa` plant samples: one a sample,
/// up to [`PLANT_JOB_ROOM_MAX`] (past it, the full-screen shade lights the rest).
pub(super) fn plant_job_room(aa: u32) -> u64 {
    (u64::from(aa) * u64::from(aa)).clamp(1, PLANT_JOB_ROOM_MAX)
}

/// A typical close forest needs about half the worst case. Start there, then
/// share the terrain pass's rule for growing immediately and shrinking slowly.
/// Pinned and small queues need neither a counter nor a read-back.
struct PlantJobPlan {
    room: job_room::Room,
    counts: job_room::Counts,
    cap: u64,
}

impl PlantJobPlan {
    fn new(gpu: &Gpu, cap: u64) -> Self {
        let initial = cap.div_ceil(2).max(job_room::FLOOR_JOBS);
        Self { room: job_room::Room::starting(initial), counts: job_room::Counts::new(gpu), cap }
    }

    fn resize(&mut self, gpu: &Gpu) -> Option<wgpu::Buffer> {
        let want = self.counts.take(gpu)?;
        self.room.fit(u64::from(want), self.cap, job_room::FLOOR_JOBS)
            .then(|| job_buffer(gpu, self.room.jobs))
    }
}

fn job_buffer(gpu: &Gpu, jobs: u64) -> wgpu::Buffer {
    use wgpu::BufferUsages as U;
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core plant jobs"),
        size: 16 + PLANT_JOB_BYTES * jobs,
        usage: U::STORAGE | U::COPY_SRC | U::COPY_DST,
        mapped_at_creation: false,
    })
}

fn plant_jobs(gpu: &Gpu, size: (u32, u32), jobs: u64) -> PlantJobBuffers {
    let buffer = |label: &str, bytes: u64, usage: wgpu::BufferUsages| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    use wgpu::BufferUsages as U;
    let base = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("core plant job bases"),
        size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Uint,
        usage: wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    PlantJobBuffers {
        jobs: job_buffer(gpu, jobs),
        base: base.create_view(&wgpu::TextureViewDescriptor::default()),
        _base: base,
        args: buffer("core plant job arguments", 16, U::INDIRECT | U::COPY_DST),
    }
}

/// FAR-512: the plant shade pass with its sun traced by the RTX cores against the mesh
/// path's acceleration structures (`mesh_rtx.wgsl`'s `rcSun`: the march's answer, as the
/// terrain's hardware sun), its group 3 the plant images and the TLAS (binding 30).
/// Compiled with the hardware sun's pipelines ([`super::super::mesh_core::rtx::RtxPipelines`]).
#[derive(Clone)]
#[cfg_attr(not(feature = "rtx"), allow(dead_code))]
pub struct PlantHwShade {
    pub(crate) pipeline: wgpu::RenderPipeline,
    pub(crate) images_layout: wgpu::BindGroupLayout,
    /// The split shade's lighting pass. Planning uses the ordinary plant pipelines.
    pub(crate) job: wgpu::ComputePipeline,
}

/// The binding of the TLAS in the hardware plant shade's group 3.
const PLANT_TLAS: u32 = 30;
/// PLANT-MV: the plant shade's velocity target's binding in group 3 (`plantMotionOut`).
const PLANT_MOTION: u32 = 29;

/// The plants' WGSL with the core's `rcSun` renamed `rcSunMarch` and the hardware's sun
/// (`mesh_rtx.wgsl` up to its probe) after it, its TLAS moved to group 3, binding 30.
#[cfg(feature = "rtx")]
pub fn plant_hw_source() -> Result<String> {
    plant_hw_source_for(false)
}

/// [`plant_hw_source`] for a renderer with `FEED_LIFE` (`feed_life`, [`plant_source_for`]).
#[cfg(feature = "rtx")]
pub fn plant_hw_source_for(feed_life: bool) -> Result<String> {
    terrain_ray_source(&plant_source_for(feed_life)?)
}

#[cfg(feature = "rtx")]
pub(crate) fn terrain_ray_source(plants: &str) -> Result<String> {
    ensure!(plants.matches("fn rcSun(").count() == 1, "the plant source: expected one `fn rcSun(`");
    let rtx = super::super::mesh_core::rtx::RTX;
    let sun = rtx.split("// --- the probe").next().unwrap_or(rtx);
    let tlas = "@group(3) @binding(0) var mrTlas";
    ensure!(sun.matches(tlas).count() == 1, "mesh_rtx.wgsl: expected `{tlas}`");
    let sun = sun
        .replace(tlas, &format!("@group(3) @binding({PLANT_TLAS}) var mrTlas"))
        .replace("@group(3) @binding(1) var<uniform> mr: MrOpts;", "");
    Ok(format!("enable wgpu_ray_query;\n{}\n{sun}", plants.replace("fn rcSun(", "fn rcSunMarch(")))
}

/// Compile [`PlantHwShade`] for worlds of `world_layout` drawn with `spec` (the plant pass's
/// own switches, PLANT_MODELS set). Blocks for as long as the driver takes. STEP4-MEASURE:
/// `terrain_only` traces the terrain alone (`MeshSun::HardwareTerrain`, timing only).
#[cfg(feature = "rtx")]
pub(crate) fn build_plant_hw_shade(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, spec: Specialization, wrap_z: bool, terrain_only: bool) -> Result<PlantHwShade> {
    // APP-LEAK: its ray-query pipelines compile in one turn (`pipeline_cache::ray_query_turn`).
    crate::pipeline_cache::ray_query_turn(|| build_plant_hw_shade_now(gpu, world_layout, spec, wrap_z, terrain_only))
}

#[cfg(feature = "rtx")]
fn build_plant_hw_shade_now(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, spec: Specialization, wrap_z: bool, terrain_only: bool) -> Result<PlantHwShade> {
    gpu.validated("core plant shade (hardware sun)", || {
        let feed_life = spec.0[shader::FEED_LIFE];
        let source = plant_hw_source_for(feed_life)?;
        let mut spec = spec;
        spec.0[10] = true;
        let constants = module_constants(&source, spec, wrap_z)?;
        let mut constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        // RF-SWITCH 4a: under FEED_LIFE the plants are in no stop geometry (they left the
        // chunk meshes): the terrain in hardware, then the march over the plant bricks
        // (`MeshSun::HardwarePlantMarch`'s rule).
        if feed_life || terrain_only {
            constants.retain(|(k, _)| *k != "MR_SUN");
            constants.push(("MR_SUN", if terrain_only { 2.0 } else { 3.0 }));
        }
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core plants (hardware sun)"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let vertex = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen"),
            source: wgpu::ShaderSource::Wgsl(shader::Shader::Fullscreen.runtime_source().into()),
        });
        let mut entries = plant_image_entries();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: PLANT_TLAS,
            visibility: wgpu::ShaderStages::FRAGMENT.union(wgpu::ShaderStages::COMPUTE),
            ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
            count: None,
        });
        let images_layout = layout(gpu, "core plant images (hardware sun)", &entries);
        let (cam, data) = (cam_layout(gpu), plant_data_layout(gpu, feed_life));
        let pipeline = render_pipeline(
            gpu,
            "core plant shade (hardware sun)",
            &[Some(world_layout), Some(&data), Some(&cam), Some(&images_layout)],
            64,
            (&vertex, "main", &[]),
            (&module, "rcPlantShade", &constants),
            &[over(wgpu::TextureFormat::Rgba16Float), plain(occluder_format())],
            false,
            1,
        );
        let compute_data = plant_data_compute_layout(gpu, feed_life);
        let layouts = [Some(world_layout), Some(&compute_data), Some(&cam), Some(&images_layout)];
        let job = compute_pipeline(gpu, "core plant jobs (hardware sun)", &layouts, &module, "rcPlantJob", &constants);
        Ok(PlantHwShade { pipeline, images_layout, job })
    })
}

/// What [`Life::record`] shades the plants' sun with in hardware: the shade pass, the TLAS and
/// which structures it is (a new one when the hardware sun's are made afresh).
#[cfg_attr(not(feature = "rtx"), allow(dead_code))]
pub(crate) struct PlantHw<'a> {
    pub shade: &'a PlantHwShade,
    pub tlas: &'a wgpu::Tlas,
    pub epoch: u64,
}

#[path = "plant_vis_count.rs"]
mod plant_vis_count;
use plant_vis_count::VisibilityCount;

struct Image {
    view: wgpu::TextureView,
    /// Logical texture bytes, from the descriptor (driver overhead excluded).
    bytes: u64,
}

/// PLANT-MV: a one-texel R32Uint storage image: the plant shade's velocity binding when the
/// picture has no velocity target (the shade never writes it then).
fn storage_image(gpu: &Gpu, label: &str) -> Image {
    let texture = gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Uint,
        usage: wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    Image { view: texture.create_view(&Default::default()), bytes: 4 }
}

fn image(gpu: &Gpu, label: &str, size: (u32, u32), format: wgpu::TextureFormat, samples: u32) -> Image {
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    #[cfg(test)]
    let usage = if matches!(label, "core plant ids" | "core occluder") { usage | wgpu::TextureUsages::COPY_SRC } else { usage };
    let texture = gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    Image {
        view: texture.create_view(&Default::default()),
        bytes: u64::from(size.0) * u64::from(size.1) * u64::from(samples)
            * u64::from(format.block_copy_size(None).expect("life target has a texel byte size")),
    }
}

struct Layer {
    colour: Image,
    fig: Image,
    emit: Image,
    depth: Image,
}

impl Layer {
    fn bytes(&self) -> u64 {
        self.colour.bytes + self.fig.bytes + self.emit.bytes + self.depth.bytes
    }
}

// Every figure pipeline shares the sample format of lifeFigSample in rcore_life.wgsl.
const FIG_LOW: wgpu::TextureFormat = wgpu::TextureFormat::R8Uint;

/// Figures, rigged models and ground cover all read the same occluder; SENSOR: beside it the
/// terrain's depth and the sensor view's record ([`sensor_entries`]).
pub(super) fn figure_images_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let [terrain, record] = sensor_entries();
    layout(gpu, "core animal images", &[texture_entry(16, wgpu::TextureSampleType::Float { filterable: false }, false), terrain, record])
}

/// SENSOR: the terrain's depth (the core's, binding 31) and the sensor view's record
/// (binding 32), which the animal layers' fragments write (`rcore_sensor_record.wgsl`): in
/// every group 3 the animal layers draw with. With the sensor off the record is a 16-byte
/// placeholder ([`Life::sensor_none`]) and nothing writes it.
pub(super) fn sensor_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        texture_entry(SENSOR_TERRAIN_BINDING, wgpu::TextureSampleType::Float { filterable: false }, false),
        wgpu::BindGroupLayoutEntry {
            binding: SENSOR_RECORD_BINDING,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
    ]
}
pub(super) const SENSOR_TERRAIN_BINDING: u32 = 31;
pub(super) const SENSOR_RECORD_BINDING: u32 = 32;

/// SENSOR: the two bindings of [`sensor_entries`]: the terrain's `depth` and the record.
pub(super) fn sensor_bindings<'a>(depth: &'a wgpu::TextureView, record: &'a wgpu::Buffer) -> [(u32, wgpu::BindingResource<'a>); 2] {
    [(SENSOR_TERRAIN_BINDING, wgpu::BindingResource::TextureView(depth)), (SENSOR_RECORD_BINDING, record.as_entire_binding())]
}

pub(super) fn figure_targets() -> [Option<wgpu::ColorTargetState>; 3] {
    use wgpu::TextureFormat as F;
    [F::Rgba16Float, FIG_LOW, F::Rgba16Float].map(plain)
}

/// An animal layer (`name` A or B) of `size` pixels.
fn layer(gpu: &Gpu, name: &str, size: (u32, u32)) -> Layer {
    use wgpu::TextureFormat as F;
    Layer {
        colour: image(gpu, &format!("core animals {name} colour"), size, F::Rgba16Float, FIG_SAMPLES),
        fig: image(gpu, &format!("core animals {name} figure"), size, FIG_LOW, FIG_SAMPLES),
        emit: image(gpu, &format!("core animals {name} emission"), size, F::Rgba16Float, FIG_SAMPLES),
        depth: image(gpu, &format!("core animals {name} depth"), size, F::Depth32Float, FIG_SAMPLES),
    }
}

/// Opt-in measurement only; no changes to allocation, bindings, or drawing.
/// The harness enters the free camera after settling the live world. Discard its
/// first three seconds, then count every Life::record for at least sixty seconds.
struct LayerBStudy {
    out: std::path::PathBuf,
    start: std::time::Instant,
    sample_start: Option<std::time::Instant>,
    frames: u64,
    b_frames: u64,
    fine_b_frames: u64,
    animal_frames: u64,
    max_figures: usize,
    finished: bool,
}

impl LayerBStudy {
    fn from_env() -> Option<Self> {
        Some(Self {
            out: std::env::var_os("CUBARIUM_LAYER_B_STUDY")?.into(),
            start: std::time::Instant::now(),
            sample_start: None,
            frames: 0,
            b_frames: 0,
            fine_b_frames: 0,
            animal_frames: 0,
            max_figures: 0,
            finished: false,
        })
    }

    fn observe(&mut self, targets: &Targets, figures: usize, has_b: bool, fine_b: bool) {
        if self.finished || self.start.elapsed().as_secs_f64() < 3.0 {
            return;
        }
        let start = *self.sample_start.get_or_insert_with(std::time::Instant::now);
        self.frames += 1;
        self.b_frames += u64::from(has_b);
        self.fine_b_frames += u64::from(fine_b);
        self.animal_frames += u64::from(figures > 0);
        self.max_figures = self.max_figures.max(figures);
        let elapsed = start.elapsed().as_secs_f64();
        if elapsed < 60.0 {
            return;
        }
        // LAYER-B-RECT: B's bytes a pixel of its own allocation (today's full-screen figure).
        let bytes = targets.b.bytes();
        let alloc = targets.b_plan.alloc;
        let bytes_per_pixel = bytes / (u64::from(alloc.0) * u64::from(alloc.1));
        let fraction = self.b_frames as f64 / self.frames as f64;
        let report = serde_json::json!({
            "wall_s": elapsed, "frames": self.frames, "b_frames": self.b_frames,
            "b_fraction": fraction, "fine_b_frames": self.fine_b_frames,
            "animal_frames": self.animal_frames, "max_figures": self.max_figures,
            "raster": targets.size, "b_descriptor_bytes": bytes,
            "b_bytes_per_pixel": bytes_per_pixel,
            "b_bytes_1080p": bytes_per_pixel * 1920 * 1080,
            "b_bytes_4k": bytes_per_pixel * 3840 * 2160,
            "stop_lazy_allocation": fraction > 0.30,
        });
        self.finished = true;
        if let Err(error) = std::fs::write(&self.out, format!("{report}\n")) {
            eprintln!("LAYER-B study write failed: {error}");
        }
        eprintln!("LAYER-B {report}");
    }
}

struct Targets {
    size: (u32, u32),
    /// The core targets' generation the groups bind ([`CoreTargets::generation`]).
    generation: u64,
    a: Layer,
    a_plan: super::layer_b::Plan,
    a_origin: (u32, u32),
    /// LAYER-B-RECT ([`super::layer_b`]): layer B at its plan's size, and the screen pixel its
    /// texel (0, 0) stands for this frame.
    b: Layer,
    b_plan: super::layer_b::Plan,
    b_origin: (u32, u32),
    plant_ids: Image,
    plant_depth: Image,
    occluder: Image,
    fig_images: wgpu::BindGroup,
    fig_images_core: wgpu::BindGroup,
    /// SENSOR: the record `fig_images` and `fig_images_core` bind (`None`: the placeholder).
    sensor_bound: Option<wgpu::Buffer>,
    comp_images: wgpu::BindGroup,
    plant_images: Option<wgpu::BindGroup>,
    plant_jobs: PlantJobBuffers,
}

/// What the passes draw into and read from: the core's outputs at this size.
pub(super) struct CoreTargets<'a> {
    /// The cover's wind bound, where a settled cover brick's box can be made (the wind and the
    /// view bounded): the card's cull skips a brick wholly off the picture with it.
    pub cover_wind: Option<f32>,
    /// COVER-CULL: whether the terrain's tiles may skip a settled cover brick too (with
    /// `cover_wind`): the mesh path at four samples, and at one under the card's cull of every
    /// entry. At one sample a figure fragment at a vine pixel can ask for next picture's vine
    /// tiles (`rcore_life.wgsl` `lifeFigureHidden`, under the `feedback` shade cost), and a brick
    /// the tiles skip asks for none: it touches no tile with a vine pixel (`fineRectHidden` gives
    /// a marked tile to the draw), and its fragments lie in the tiles it touches.
    pub cover_terrain: bool,
    pub figure_coverage: Option<&'a wgpu::TextureView>,
    pub colour: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub surface: &'a wgpu::TextureView,
    /// Which allocation of the core's targets these are: the groups are rebuilt whenever it
    /// differs from the one they bind, however many frames the life passes sat out (ASTRA D2).
    pub generation: u64,
    /// PLANT-MV: the velocity target the plant shade writes and what it writes it from (FSR
    /// with object motion only).
    pub motion: Option<super::temporal::ObjectMotion<'a>>,
    /// SENSOR: the sensor view's record this frame (`None`: the sensor is off).
    pub sensor: Option<&'a wgpu::Buffer>,
}

#[derive(Clone, Copy)]
enum FigurePath {
    March,
    PerCube,
    #[cfg(feature = "rtx")]
    Hardware,
}

/// Both draws use the same module, layouts and specialisation. Keep those inputs
/// with the warmed pipeline so a profiler can request its variant on any clone.
struct FigureShader {
    path: FigurePath,
    module: wgpu::ShaderModule,
    layouts: [wgpu::BindGroupLayout; 4],
    constants: Vec<(String, f64)>,
}

struct FigureLayer {
    normal: wgpu::RenderPipeline,
    shader: FigureShader,
    counted: OnceLock<Result<wgpu::RenderPipeline>>,
}

impl FigureShader {
    fn warm(self, gpu: &Gpu) -> Arc<FigureLayer> {
        Arc::new(FigureLayer { normal: self.compile(gpu, false), shader: self, counted: OnceLock::new() })
    }

    fn compile(&self, gpu: &Gpu, counted: bool) -> wgpu::RenderPipeline {
        let (label, fragment) = match (self.path, counted) {
            (FigurePath::March, false) => ("core animal layer", "rcFigFrag"),
            (FigurePath::March, true) => ("core animal layer (counting)", "rcFigFragCount"),
            (FigurePath::PerCube, false) => ("core animal layer (per cube)", "rcFigCachedFrag"),
            (FigurePath::PerCube, true) => ("core animal layer (per cube, counting)", "rcFigCachedFragCount"),
            #[cfg(feature = "rtx")]
            (FigurePath::Hardware, false) => ("core animal layer (hardware sun)", "rcFigFrag"),
            #[cfg(feature = "rtx")]
            (FigurePath::Hardware, true) => ("core animal layer (hardware sun, counting)", "rcFigFragCount"),
        };
        let mut constants: Vec<_> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let vertex_len = constants.len();
        if matches!(self.path, FigurePath::PerCube) {
            constants.push(("FIG_CACHED_SUN", 1.0));
        }
        render_pipeline(
            gpu,
            label,
            &self.layouts.each_ref().map(Some),
            32,
            (&self.module, "rcFigVert", &constants[..vertex_len]),
            (&self.module, fragment, &constants),
            &figure_targets(),
            true,
            FIG_SAMPLES,
        )
    }
}

impl FigureLayer {
    fn pipeline(&self, gpu: &Gpu, counted: bool) -> Result<&wgpu::RenderPipeline> {
        if !counted {
            return Ok(&self.normal);
        }
        self.counted.get_or_init(|| {
            let build = || gpu.validated("counted animal layer", || Ok(self.shader.compile(gpu, true)));
            // The normal hardware layer already held a turn during warm-up.
            #[cfg(feature = "rtx")]
            if matches!(self.shader.path, FigurePath::Hardware) {
                return crate::pipeline_cache::ray_query_turn(build);
            }
            build()
        }).as_ref().map_err(|error| anyhow!("{error:#}"))
    }
}

#[derive(Clone)]
struct FigureCubePipelines {
    compute: wgpu::ComputePipeline,
    compute_layout: wgpu::BindGroupLayout,
    images_layout: wgpu::BindGroupLayout,
    layer: Arc<FigureLayer>,
}

struct FigureCubeFrame {
    offsets: Vec<u32>,
    images: wgpu::BindGroup,
}

#[allow(clippy::too_many_arguments)]
fn record_cube_sun(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pipes: &FigureCubePipelines,
    #[cfg(feature = "rtx")]
    hw: Option<(&wgpu::ComputePipeline, &wgpu::BindGroupLayout, &wgpu::Tlas)>,
    #[cfg(not(feature = "rtx"))]
    _hw: Option<()>,
    answers: &mut Option<wgpu::Buffer>,
    world: &wgpu::BindGroup,
    data: &wgpu::BindGroup,
    camera: &wgpu::BindGroup,
    depth: &wgpu::TextureView,
    sensor: (&wgpu::TextureView, &wgpu::Buffer),
    tiles: usize,
    draws: impl Iterator<Item = (u32, u32, u32)>,
) -> Option<FigureCubeFrame> {
    const GROUP: u32 = 64;
    let limits = gpu.device.limits();
    // The per-draw offset travels in a float immediate, exactly up to 2^24.
    let byte_limit = u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size).min(4 * (1 << 24));
    let mut offsets = vec![0; tiles];
    let mut jobs = Vec::new();
    let mut end = 0u32;
    for (tile, first, count) in draws {
        offsets[tile as usize] = end;
        end = end.checked_add(count)?;
        if u64::from(end) * 4 > byte_limit { return None; }
        for start in (0..count).step_by(GROUP as usize) {
            jobs.push([tile, first + start, (count - start).min(GROUP), offsets[tile as usize] + start]);
        }
    }
    if jobs.is_empty() { return None; }
    let job_bytes = bytemuck::cast_slice(&jobs);
    let groups = limits.max_compute_workgroups_per_dimension;
    let gx = (jobs.len() as u32).min(groups);
    let gy = (jobs.len() as u32).div_ceil(gx);
    if gy > groups || job_bytes.len() as u64 > byte_limit { return None; }
    let needed = u64::from(end) * 4;
    if answers.as_ref().is_none_or(|buffer| buffer.size() < needed) {
        *answers = Some(gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core animal sun answer cache"),
            size: needed.next_power_of_two().min(byte_limit),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }));
    }
    let answers = answers.as_ref().unwrap();
    let jobs = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core animal sun workgroups"),
        size: job_bytes.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&jobs, 0, job_bytes);
    #[cfg(feature = "rtx")]
    let (compute_pipe, compute) = match hw {
        Some((pipe, compute_layout, tlas)) => (
            pipe,
            group(gpu, "core animal hardware sun writes", compute_layout, &[
                (18, answers.as_entire_binding()),
                (19, jobs.as_entire_binding()),
                (PLANT_TLAS, tlas.as_binding()),
            ]),
        ),
        None => (
            &pipes.compute,
            group(gpu, "core animal sun writes", &pipes.compute_layout, &[
                (18, answers.as_entire_binding()),
                (19, jobs.as_entire_binding()),
            ]),
        ),
    };
    #[cfg(not(feature = "rtx"))]
    let (compute_pipe, compute) = (
        &pipes.compute,
        group(gpu, "core animal sun writes", &pipes.compute_layout, &[
            (18, answers.as_entire_binding()),
            (19, jobs.as_entire_binding()),
        ]),
    );
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("core animal sun per cube"),
            timestamp_writes: None,
        });
        pass.set_pipeline(compute_pipe);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, data, &[]);
        pass.set_bind_group(2, camera, &[]);
        pass.set_bind_group(3, &compute, &[]);
        pass.dispatch_workgroups(gx, gy, 1);
    }
    let [terrain, record] = sensor_bindings(sensor.0, sensor.1);
    let images = group(gpu, "core animal sun reads", &pipes.images_layout, &[
        (16, wgpu::BindingResource::TextureView(depth)),
        (17, answers.as_entire_binding()),
        terrain, record,
    ]);
    Some(FigureCubeFrame { offsets, images })
}

pub(super) struct FigureLayers {
    packed: figures::Packed,
    sun_uploaded: bool,
    laps: Vec<(i32, i32)>,
    needs: [super::layer_b::Need; 2],
}

pub(super) struct Life {
    world_size: (u32, u32, u32),
    /// WRAP-RENDER: the world wraps in z too (a torus): laps both ways, the ≥ 1 px rule.
    wrap_z: bool,
    s: u32,
    rise: u32,
    base: i32,
    plant_aa: u32,
    /// FREE-CAM-OOM: the plants' supersample as configured (`plant_aa` is at most this, lower
    /// only while [`Life::cap_plant_aa`] holds it down).
    plant_aa_full: u32,
    /// RF-ROOM-FIT: the split shade's room in jobs a pixel, pinned by the free camera's
    /// memory fit, a bench or a test (`None`: [`plant_job_room`]).
    pub(super) job_room: Option<u64>,
    job_plan: Option<PlantJobPlan>,
    cord_reach: f32,
    life_buffer: wgpu::Buffer,
    cam_group: wgpu::BindGroup,
    /// RF-VRAM: what `cam_group` is made of, to make it again when the sky cut's cells are
    /// made ([`Life::follow_sky_cut`]), and the cells' generation it holds.
    cam_layout: wgpu::BindGroupLayout,
    core_cam: wgpu::Buffer,
    bricks: (wgpu::TextureView, wgpu::TextureView),
    sky_cut_gen: u64,
    fig_layer: Arc<FigureLayer>,
    fig_cubes: FigureCubePipelines,
    fig_cube_answers: Option<wgpu::Buffer>,
    fig_composite: [wgpu::RenderPipeline; 2],
    fig_images_layout: wgpu::BindGroupLayout,
    comp_layout: wgpu::BindGroupLayout,
    /// RB-UNTANGLE-5: `fig_data`'s layout, to bind a replacement renderer's models ([`Life::rebind`]).
    data_layout: wgpu::BindGroupLayout,
    /// The renderer's figure models (binding 0, the renderer's buffer) and the core's own.
    fig_data: wgpu::BindGroup,
    fig_buffers: [wgpu::Buffer; 4],
    plant: Option<PlantPipelines>,
    /// Compute bindings for each prepared plant ring slot, keyed by buffer identity.
    plant_data_compute_groups: Vec<([wgpu::Buffer; 2], wgpu::BindGroup)>,
    targets: Option<Targets>,
    /// RC-LOD: plant cells whose face texels span fewer pixels than this are shaded as one
    /// box (one texel a face); 0 shades every texel.
    plant_lod: f32,
    /// RESOLVE-LEVELS: the picture whose pixels choose levels (the far plant level's
    /// handover, the figure probes' bands): the output picture, which under the temporal
    /// resolve is larger than the target drawn into. (0, 0): the target's own size.
    lod_size: (u32, u32),
    test_all_glyphs: bool,
    cover_faces: bool,
    /// FAR-512: the plant passes' work counters (`rcore_plant.wgsl` `plantCount`), the
    /// visibility pass's counting build, and what the last
    /// frame drew.
    counts: crate::wgpu_backend::work_count::WorkCounter,
    /// MODELS-SHADOW: the core's fine sun buffer the camera group binds.
    extra: wgpu::Buffer,
    vis_count: Option<VisibilityCount>,
    /// PLANT-WHY: a counted frame's pipeline statistics of the plant visibility pass as the
    /// timed frames draw it (made when counting first starts, where the device has them), and
    /// whether the last frame wrote them.
    vis_stats: Option<super::plant_why::VisStats>,
    stats_drawn: bool,
    /// FIGURE-WHY: a counted frame's pipeline statistics of the animal layers as the timed
    /// frames draw them (by layer and model kind), and whether the last frame wrote them.
    fig_stats: Option<super::plant_why::VisStats>,
    fig_stats_drawn: bool,
    pub(super) last_draws: LifeDraws,
    plant_shade_drawn: bool,
    /// FAR-512: the hardware plant shade's group 3, for (structures, targets) `.0` and the
    /// shade's layout `.1` (WARM-KEY-FIX: a set of hardware sun pipelines compiled apart).
    hw_images: Option<((u64, u64), wgpu::BindGroupLayout, wgpu::BindGroup)>,
    /// The hardware fine/animal layer's group 3 and optional grass sun writes.
    #[cfg(feature = "rtx")]
    fine_hw_images: Option<fine_hw_sun::ReceiverImages>,
    /// FINE-PLANTS-3: how many plants handing over the list (`plantHand`, FINE-PLANTS-6: in
    /// the core's `rcExtra`, `fine_sun::HAND_AT`) held last.
    hand_listed: u32,
    /// FINE-PLANTS-3: what the plant images bind for the fine pass's buffers when it draws
    /// nothing, and the buffers they bind now (`None`: made again before the next shade).
    fine_none: wgpu::Buffer,
    /// SENSOR: the record's placeholder while the sensor is off (16 bytes, never written).
    sensor_none: wgpu::Buffer,
    fine_bound: Option<wgpu::Buffer>,
    /// PLANT-MV: the plant shade's velocity binding when no target is given (one texel, never
    /// written), the view the plant groups bind, and the last plant draw a picture drew (its
    /// serial and clock).
    velocity_none: Image,
    velocity_bound: Option<wgpu::TextureView>,
    last_draw: Option<(u64, f32)>,
    /// Targets made so far (the hardware group's key).
    serial: u64,
    /// FAR-512: the plant shade split into its plan, its jobs and itself (on by default).
    split_shade: bool,
    /// FAR-512: an animal tile drawn only on the laps where it can be in view (default on).
    pub(super) cull_figure_laps: bool,
    /// FINE-VOXEL trial: this frame's fine models ([`super::fine`]), drawn into the figure
    /// layers by the next [`Life::record`] (which takes it).
    pub(super) fine: Option<super::fine::FineFrame>,
    layer_b_study: Option<LayerBStudy>,
    /// LAYER-B-RECT: draw any cross-fade into the full-screen layer B (today's), not its rect
    /// (a test and debug switch).
    pub(super) full_layer_b: bool,
    /// VRAM-LAYER-A: full-screen reference for tests and diagnostics.
    pub(super) full_layer_a: bool,
    /// RF-LIFE: what the plant pass draws under `FEED_LIFE` ([`super::RenderCore::set_life_draw`]).
    pub(super) life_draw: Option<LifeDraw>,
    /// Its group 1 (render passes, compute passes), kept while it binds the same buffers.
    life_groups: Option<(Vec<wgpu::Buffer>, wgpu::BindGroup, wgpu::BindGroup)>,
    /// RF-SWITCH: the cull of its cells on the GPU, and whether it runs
    /// (on by default; off draws every cell on every lap, a bench's and a test's switch).
    feed_pipes: Option<FeedPipelines>,
    life_cull: Option<LifeCull>,
    pub(super) cull_life: bool,
    #[cfg(test)]
    pub(super) cull_fine_plants: bool,
    #[cfg(test)]
    pub(super) culled_plant_args: Option<(wgpu::Buffer, u64)>,
    #[cfg(test)]
    pub(super) culled_cover_args: Option<(wgpu::Buffer, u64, u64)>,
    /// HIDDEN-CULL: the list the last picture's culled records read their instances through.
    #[cfg(test)]
    pub(super) culled_remap: Option<wgpu::Buffer>,
    /// FAR-COVER-2: the far level of the plant cells (made when a look first asks for it),
    /// and its draw's group 1, kept while it binds the same buffers.
    pub(super) far: Option<plant_far::FarCover>,
    far_group: Option<(Vec<wgpu::Buffer>, wgpu::BindGroup)>,
}

/// PLANT-WHY: the plant counter slot holding the instances' vertex count (`indirect_word`).
pub(super) const PLANT_VERTICES_SLOT: usize = 35;
/// FIGURE-WHY: the first of the animals' counter slots (`rcore_figure.wgsl`'s `FIG_N_FRAGS`,
/// then `FIG_N_SUNS` and `FIG_N_CUBE_SUNS`), between the base plant counters and census.
pub(super) const FIGURE_FRAGS_SLOT: usize = 36;
/// First of the twelve cell census slots, followed by the far draw and fragment census.
pub(super) const PLANT_CELL_CENSUS_SLOT: usize = 44;

/// FAR-512: voxels past a figure tile's sphere its cells may still be drawn (the pose's settle
/// and breath, a rigged part's bones), when a lap's draws are culled.
const FIGURE_CULL_MARGIN: f32 = 16.0;

/// FAR-512: what [`Life::record`]'s last frame drew: laps and instances.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LifeDraws {
    /// The plant cells (instances a lap), the laps they were drawn on, and the instances
    /// drawn in all (PLANT-CULL: on each lap only the blocks of cells that can be in view).
    pub plant_cells: u32,
    pub plant_laps: u32,
    pub plant_instances: u64,
    /// PLANT-WHY: coarse draws (one indirect cell draw per lap under `FEED_LIFE`, plus
    /// a far draw when active). Vertex references count the cells alone.
    pub plant_draws: u32,
    pub plant_vertices: u64,
    /// The animals: laps, draws and instances (figure parts) drawn in all.
    pub figure_laps: u32,
    pub figure_draws: u32,
    pub figure_instances: u64,
    /// FIGURE-WHY: body-cube instances the lap cull left out (an instance a lap not in view),
    /// those a fine model stands in for (once a layer), the drawn instances by the distance
    /// band of their tile's anchor, in pixels a world voxel ([`super::figure_why::BAND_EDGES`]), the bytes
    /// the frame uploaded for the body cubes (their buffers and the fine models' figure
    /// records), and the pixels of animal layers A and B the frame drew (each cleared and
    /// stored at four samples a pixel; 0: not drawn).
    pub figure_culled_instances: u64,
    pub figure_hidden_instances: u64,
    pub figure_instances_by_band: [u64; 5],
    pub figure_upload_bytes: u64,
    pub figure_layer_px: [u64; 2],
}

#[derive(Clone)]
struct PlantPipelines {
    /// RF-LIFE: built with `FEED_LIFE` (the cells are a [`LifeDraw`]'s), and the group 1
    /// layouts that go with it (render passes, compute passes).
    feed_life: bool,
    data_layout: wgpu::BindGroupLayout,
    compute_layout: wgpu::BindGroupLayout,
    vis: wgpu::RenderPipeline,
    shade: wgpu::RenderPipeline,
    images_layout: wgpu::BindGroupLayout,
    /// FAR-512: the split shade's plan and job passes.
    plan: wgpu::ComputePipeline,
    args: wgpu::ComputePipeline,
    job: wgpu::ComputePipeline,
    /// FAR-512: what the visibility pass's counting build is made from.
    module: wgpu::ShaderModule,
    constants: Vec<(String, f64)>,
    vis_layouts: [wgpu::BindGroupLayout; 3],
}

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct FigurePush {
    k: [i32; 4],
    atlas: [f32; 4],
}

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct PlantPush {
    geom: [i32; 4],
    k: [i32; 4],
    t: [f32; 4],
    layer: [f32; 4],
}

pub(super) fn module_constants(source: &str, spec: Specialization, wrap_z: bool) -> Result<Vec<(String, f64)>> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!("{}", e.emit_to_string(source)))?;
    Ok(shader::constants_for(&module, spec, wrap_z))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_pipeline(
    gpu: &Gpu,
    label: &str,
    layouts: &[Option<&wgpu::BindGroupLayout>],
    immediate_size: u32,
    vs: (&wgpu::ShaderModule, &str, &[(&str, f64)]),
    fs: (&wgpu::ShaderModule, &str, &[(&str, f64)]),
    targets: &[Option<wgpu::ColorTargetState>],
    depth: bool,
    samples: u32,
) -> wgpu::RenderPipeline {
    let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: layouts,
        immediate_size,
    });
    crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: vs.0,
            entry_point: Some(vs.1),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: vs.2,
                ..Default::default()
            },
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: fs.0,
            entry_point: Some(fs.1),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: fs.2,
                ..Default::default()
            },
            targets,
        }),
        primitive: Default::default(),
        depth_stencil: depth.then_some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        // The app's own driver cache too, as the core's (WARM-LIFE).
        cache: gpu.disk_pipeline_cache(),
    })
}

pub(super) fn plain(format: wgpu::TextureFormat) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    })
}

fn over(format: wgpu::TextureFormat) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })
}

/// FAR-COVER-2: the far blocks' visibility pipeline over `pl`'s module (FEED_LIFE only), with
/// fragment entry `fs`; with `count_depth` (the counting build's group 3) its two targets.
fn plant_far_pipeline(gpu: &Gpu, pl: &PlantPipelines, fs: &str, count_depth: Option<&wgpu::BindGroupLayout>) -> wgpu::RenderPipeline {
    let constants: Vec<_> = pl.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let [w, d, c] = &pl.vis_layouts;
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    let writes = Some(wgpu::ColorTargetState {
        format: wgpu::TextureFormat::R16Float,
        blend: Some(wgpu::BlendState { color: add, alpha: add }),
        write_mask: wgpu::ColorWrites::RED,
    });
    let ids = plain(wgpu::TextureFormat::Rg32Uint);
    let (layouts, targets): (Vec<Option<&wgpu::BindGroupLayout>>, Vec<_>) = match count_depth {
        Some(depth) => (vec![Some(w), Some(d), Some(c), Some(depth)], vec![ids, writes]),
        None => (vec![Some(w), Some(d), Some(c)], vec![ids]),
    };
    render_pipeline(gpu, "core plant far blocks", &layouts, 64,
        (&pl.module, "rcPlantFarVert", &constants), (&pl.module, fs, &constants), &targets, true, 1)
}

/// RC-LIFE's pipelines and bind group layouts: everything [`Life::new`] used to compile,
/// built with the core's ([`super::CorePipelines::build`], WARM-LIFE) so the app's background
/// build covers them and the first free frame only makes buffers and targets. They depend on
/// the world layout, the effect switches and whether plants are drawn as models
/// ([`super::CorePipelines::fits`]). Cheap to clone (wgpu handles).
#[derive(Clone)]
pub(super) struct LifePipelines {
    cam_layout: wgpu::BindGroupLayout,
    data_layout: wgpu::BindGroupLayout,
    fig_images_layout: wgpu::BindGroupLayout,
    comp_layout: wgpu::BindGroupLayout,
    fig_layer: Arc<FigureLayer>,
    fig_cubes: FigureCubePipelines,
    fig_composite: [wgpu::RenderPipeline; 2],
    plant: Option<PlantPipelines>,
    vis_count: Option<VisibilityCount>,
    feed: Option<FeedPipelines>,
}

#[derive(Clone)]
struct FeedPipelines {
    cull: CullPipelines,
    far: plant_far::Pipes,
    far_vis: wgpu::RenderPipeline,
}

impl LifePipelines {
    /// Compile the animals' pipelines, and the plants' when `plant_models` (the renderer
    /// draws plants as models), for worlds of `world_layout` drawn with `spec`. The plants'
    /// compile on a thread of their own beside the animals'. Blocks for as long as the
    /// driver takes; safe on any thread.
    pub(super) fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, spec: Specialization, wrap_z: bool, plant_models: bool) -> Result<Self> {
        use wgpu::TextureFormat as F;
        use wgpu::TextureSampleType as T;
        let cam_layout = cam_layout(gpu);
        let vertex = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fullscreen"),
            source: wgpu::ShaderSource::Wgsl(shader::Shader::Fullscreen.runtime_source().into()),
        });

        // The plants, when the renderer draws them as models.
        let plants = || {
            gpu.validated("core plant pipelines", || {
                let feed_life = spec.0[shader::FEED_LIFE];
                let source = plant_source_for(feed_life)?;
                let mut spec = spec;
                spec.0[10] = true; // PLANT_MODELS: `plantHidden` names the pass's cells
                let constants = module_constants(&source, spec, wrap_z)?;
                let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("core plants"),
                    source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
                });
                let data_layout = plant_data_layout(gpu, feed_life);
                let images_layout = layout(gpu, "core plant images", &plant_image_entries());
                let vis = render_pipeline(
                    gpu,
                    "core plant visibility",
                    &[Some(world_layout), Some(&data_layout), Some(&cam_layout)],
                    64,
                    (&module, "rcPlantVert", &constants),
                    (&module, "rcPlantVis", &constants),
                    // PLANT-WHY: no sample words under the depth-only probe.
                    &[Some(wgpu::ColorTargetState {
                        format: F::Rg32Uint,
                        blend: None,
                        write_mask: super::plant_why::PlantWhy::get().sample_writes(),
                    })],
                    true,
                    1,
                );
                let shade = render_pipeline(
                    gpu,
                    "core plant shade",
                    &[Some(world_layout), Some(&data_layout), Some(&cam_layout), Some(&images_layout)],
                    64,
                    (&vertex, "main", &[]),
                    (&module, "rcPlantShade", &constants),
                    &[over(F::Rgba16Float), plain(occluder_format())],
                    false,
                    1,
                );
                let compute_data = plant_data_compute_layout(gpu, feed_life);
                let layouts = [Some(world_layout), Some(&compute_data), Some(&cam_layout), Some(&images_layout)];
                let plan = compute_pipeline(gpu, "core plant plan", &layouts, &module, "rcPlantPlan", &constants);
                let args = compute_pipeline(gpu, "core plant arguments", &layouts, &module, "rcPlantArgs", &constants);
                let job = compute_pipeline(gpu, "core plant jobs", &layouts, &module, "rcPlantJob", &constants);
                let plant = PlantPipelines {
                    feed_life,
                    data_layout: data_layout.clone(),
                    compute_layout: compute_data.clone(),
                    vis,
                    shade,
                    images_layout,
                    plan,
                    args,
                    job,
                    module: module.clone(),
                    constants: constants.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
                    vis_layouts: [world_layout.clone(), data_layout.clone(), cam_layout.clone()],
                };
                let vis_count = VisibilityCount::new(gpu, &plant);
                let feed = feed_life.then(|| FeedPipelines {
                    cull: CullPipelines::build(gpu),
                    far: plant_far::Pipes::build(gpu),
                    far_vis: plant_far_pipeline(gpu, &plant, "rcPlantFarVis", None),
                });
                Ok((plant, vis_count, feed))
            })
        };

        // The animals.
        let animals = || {
            gpu.validated("core animal pipelines", || {
                let source = figure_source()?;
                let fig_constants = module_constants(&source, spec, wrap_z)?;
                let constants: Vec<_> = fig_constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("core animals"),
                    source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
                });
                // The figure pass's data layout (`geometry::Figures`), shared through the cache.
                let data_layout = figure_data_layout(gpu);
                let fig_images_layout = figure_images_layout(gpu);
                let cube_storage = |binding, visibility, read_only| wgpu::BindGroupLayoutEntry {
                    binding, visibility,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                };
                let [sensor_terrain, sensor_record] = sensor_entries();
                let cube_images_layout = layout(gpu, "core animal images (per cube)", &[
                    texture_entry(16, T::Float { filterable: false }, false),
                    cube_storage(17, wgpu::ShaderStages::FRAGMENT, true),
                    sensor_terrain, sensor_record,
                ]);
                let cube_compute_layout = layout(gpu, "core animal sun answers", &[
                    cube_storage(18, wgpu::ShaderStages::COMPUTE, false),
                    cube_storage(19, wgpu::ShaderStages::COMPUTE, true),
                ]);
                let comp_layout = layout(gpu, "core animal composite", &[
                    texture_entry(20, T::Float { filterable: false }, true),
                    texture_entry(21, T::Uint, true),
                    texture_entry(22, T::Depth, true),
                    texture_entry(23, T::Float { filterable: false }, true),
                    texture_entry(24, T::Uint, true),
                    texture_entry(25, T::Depth, true),
                    surface_entry(26),
                    texture_entry(27, T::Float { filterable: false }, true),
                    texture_entry(28, T::Float { filterable: false }, true),
                ]);
                let layer = |path, images: &wgpu::BindGroupLayout| FigureShader {
                    path,
                    module: module.clone(),
                    layouts: [world_layout.clone(), data_layout.clone(), cam_layout.clone(), images.clone()],
                    constants: fig_constants.clone(),
                }.warm(gpu);
                let fig_layer = layer(FigurePath::March, &fig_images_layout);
                let fig_cubes = FigureCubePipelines {
                    compute: compute_pipeline(gpu, "core animal sun per cube",
                        &[Some(world_layout), Some(&data_layout), Some(&cam_layout), Some(&cube_compute_layout)],
                        &module, "rcFigCubeSun", &constants),
                    layer: layer(FigurePath::PerCube, &cube_images_layout),
                    images_layout: cube_images_layout,
                    compute_layout: cube_compute_layout,
                };
                let composite = |entry, targets: &[Option<wgpu::ColorTargetState>]| render_pipeline(
                    gpu,
                    "core animal composite",
                    &[None, Some(&data_layout), Some(&cam_layout), Some(&comp_layout)],
                    32,
                    (&vertex, "main", &[]),
                    (&module, entry, &constants),
                    targets,
                    false,
                    1,
                );
                let fig_composite = [
                    composite("rcFigComposite", &[over(F::Rgba16Float)]),
                    composite("rcFigCoverage", &[over(F::Rgba16Float), plain(F::R8Unorm)]),
                ];
                Ok((data_layout, fig_images_layout, comp_layout, fig_layer, fig_composite, fig_cubes))
            })
        };

        // Error scopes are per thread, so each side validates on its own.
        let (animals, plant) = std::thread::scope(|s| {
            let plant = plant_models.then(|| {
                crate::pipeline_cache::spawn_compile(s, "cubarium-core-plants", plants)
            });
            let animals = animals();
            let plant = match plant {
                None => Ok(None),
                Some(Ok(t)) => t.join().map_err(|_| anyhow!("the core plant compile panicked")).and_then(|r| r.map(Some)),
                // No thread to spare: compile them here.
                Some(Err(_)) => plants().map(Some),
            };
            (animals, plant)
        });
        let (data_layout, fig_images_layout, comp_layout, fig_layer, fig_composite, fig_cubes) = animals?;
        let (plant, vis_count, feed) = plant?.map_or((None, None, None), |(plant, count, feed)| (Some(plant), Some(count), feed));
        Ok(Self {
            cam_layout,
            data_layout,
            fig_images_layout,
            comp_layout,
            fig_layer,
            fig_cubes,
            fig_composite,
            plant,
            vis_count,
            feed,
        })
    }

    /// Whether these draw the plants (built for a renderer that draws plants as models).
    pub(super) fn plant_models(&self) -> bool {
        self.plant.is_some()
    }
}

impl Life {
    #[allow(clippy::too_many_arguments)]
    fn cam_group_of(
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        core_cam: &wgpu::Buffer,
        bricks: &(wgpu::TextureView, wgpu::TextureView),
        life_buffer: &wgpu::Buffer,
        cells: &wgpu::Buffer,
        counts: &crate::wgpu_backend::work_count::WorkCounter,
        extra: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        group(gpu, "core life camera", layout, &[
            (0, core_cam.as_entire_binding()),
            (1, wgpu::BindingResource::TextureView(&bricks.0)),
            (2, wgpu::BindingResource::TextureView(&bricks.1)),
            (3, life_buffer.as_entire_binding()),
            (super::skycut::BINDING, cells.as_entire_binding()),
            (5, counts.binding()),
            (super::fine_sun::BINDING, extra.as_entire_binding()),
        ])
    }

    pub(super) fn set_scene_words(&mut self, gpu: &Gpu, cells: &wgpu::Buffer, generation: u64, extra: &wgpu::Buffer) {
        self.extra = extra.clone();
        self.cam_group = Self::cam_group_of(gpu, &self.cam_layout, &self.core_cam, &self.bricks, &self.life_buffer, cells, &self.counts, extra);
        self.sky_cut_gen = generation;
    }

    /// RF-VRAM: the camera group made again with the sky cut's cells of generation `generation`
    /// when it holds an older one (the first cut makes them, [`super::skycut::SkyCut::cells`]).
    pub(super) fn follow_sky_cut(&mut self, gpu: &Gpu, cells: &wgpu::Buffer, generation: u64) {
        if generation != self.sky_cut_gen {
            self.cam_group = Self::cam_group_of(gpu, &self.cam_layout, &self.core_cam, &self.bricks, &self.life_buffer, cells, &self.counts, &self.extra);
            self.sky_cut_gen = generation;
        }
    }

    /// The passes for `renderer`'s world, over the core's camera block and bricks, with
    /// `pipes` compiled ahead ([`LifePipelines::build`]): only buffers and bind groups here.
    pub(super) fn new(
        gpu: &Gpu,
        renderer: &VoxelRenderer,
        pipes: &LifePipelines,
        core_cam: &wgpu::Buffer,
        bricks: (&wgpu::TextureView, &wgpu::TextureView),
        sky_cut: &super::skycut::SkyCut,
        extra: &wgpu::Buffer,
    ) -> Result<Self> {
        let p = renderer.params();
        let (_, figure_pass, plant_pass) = renderer.life_inputs();
        ensure!(
            pipes.plant_models() == plant_pass.is_some(),
            "these life pipelines were built for a renderer that {} plants as models",
            if pipes.plant_models() { "draws" } else { "does not draw" }
        );
        let feedback_bytes = if super::super::mesh_core::vine_feedback() { super::super::mesh_core::VINE_TILE_BYTES as u64 } else { 4 };
        let counts = crate::wgpu_backend::work_count::WorkCounter::with_tail(gpu, "plant work counters", feedback_bytes);
        let life_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core life camera"),
            size: LIFE_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (cells, sky_cut_gen) = sky_cut.cells();
        let bricks = (bricks.0.clone(), bricks.1.clone());
        // The plant pass's fine binding (40, the fine pass's arena) when no fine pass draws:
        // one entry's room (FINE-PLANTS-5: never smaller than an element its shader reads).
        let fine_none = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core plant fine (none)"),
            size: super::fine::ENTRY_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let cam_group = Self::cam_group_of(gpu, &pipes.cam_layout, core_cam, &bricks, &life_buffer, &cells, &counts, extra);
        let sizes = [
            figures::MAX_TILES * 144,
            // The animals' figures, then the fine pass's own (COVER-FAULTS: `fine::fine_figs`).
            (figures::MAX_FIGS + super::fine::fine_figs()) * 48,
            figures::MAX_PALETTE * 32,
            figures::MAX_BONES * 48,
        ];
        let fig_buffers = sizes.map(|size| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core animal data"),
                size: size as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let fig_data = group(gpu, "core animal data", &pipes.data_layout, &[
            (0, figure_pass.models_buffer().as_entire_binding()),
            (1, fig_buffers[0].as_entire_binding()),
            (2, fig_buffers[1].as_entire_binding()),
            (3, fig_buffers[2].as_entire_binding()),
            (4, fig_buffers[3].as_entire_binding()),
        ]);
        let plant_aa = plant_pass.map_or(1, |pl| pl.motion().supersample.clamp(1, plants::MAX_SUPERSAMPLE));
        gpu.check_alive()?;
        Ok(Self {
            world_size: (p.width, p.height, p.depth),
            wrap_z: p.wrap_z,
            s: p.s,
            rise: p.rise,
            base: p.base,
            plant_aa,
            plant_aa_full: plant_aa,
            job_room: None,
            job_plan: None,
            cord_reach: p.drape_cords.reach(p.s),
            life_buffer,
            cam_group,
            cam_layout: pipes.cam_layout.clone(),
            core_cam: core_cam.clone(),
            bricks,
            sky_cut_gen,
            fig_layer: pipes.fig_layer.clone(),
            fig_cubes: pipes.fig_cubes.clone(),
            fig_cube_answers: None,
            fig_composite: pipes.fig_composite.clone(),
            fig_images_layout: pipes.fig_images_layout.clone(),
            comp_layout: pipes.comp_layout.clone(),
            data_layout: pipes.data_layout.clone(),
            fig_data,
            fig_buffers,
            plant: pipes.plant.clone(),
            plant_data_compute_groups: Vec::new(),
            targets: None,
            plant_lod: 0.0,
            lod_size: (0, 0),
            cover_faces: std::env::var_os("CUBARIUM_PLANT_BENCH_KEEP_SHARED").is_none(),
            test_all_glyphs: std::env::var_os("CUBARIUM_PLANT_BENCH_TEST_ALL_GLYPHS").is_some(),
            counts,
            extra: extra.clone(),
            vis_count: pipes.vis_count.clone(),
            vis_stats: None,
            stats_drawn: false,
            fig_stats: None,
            fig_stats_drawn: false,
            last_draws: LifeDraws::default(),
            plant_shade_drawn: false,
            hw_images: None,
            #[cfg(feature = "rtx")]
            fine_hw_images: None,
            hand_listed: 0,
            fine_none,
            sensor_none: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("drone sensor record (none)"), size: 16,
                usage: wgpu::BufferUsages::STORAGE, mapped_at_creation: false,
            }),
            fine_bound: None,
            velocity_none: storage_image(gpu, "core plant velocity (none)"),
            velocity_bound: None,
            last_draw: None,
            serial: 0,
            split_shade: true,
            cull_figure_laps: true,
            fine: None,
            layer_b_study: LayerBStudy::from_env(),
            full_layer_b: false,
            full_layer_a: false,
            life_draw: None,
            feed_pipes: pipes.feed.clone(),
            life_cull: None,
            cull_life: true,
            #[cfg(test)]
            cull_fine_plants: true,
            #[cfg(test)]
            culled_plant_args: None,
            #[cfg(test)]
            culled_cover_args: None,
            #[cfg(test)]
            culled_remap: None,
            life_groups: None,
            far: None,
            far_group: None,
        })
    }

    pub(super) fn sync_far_cover(&mut self, feed: &LifeFeed, on: bool) {
        if on && let Some(pipes) = &self.feed_pipes {
            let grid = feed.brick_grid();
            if self.far.as_ref().is_none_or(|far| far.grid() != grid) {
                self.far = Some(plant_far::FarCover::new(grid, &pipes.far));
            }
        }
        if let Some(far) = &mut self.far {
            far.sync(feed);
        }
    }

    /// RF-LIFE: whether the plant pass draws the GPU expansion (built with `FEED_LIFE`).
    pub(super) fn feeds_life(&self) -> bool {
        self.plant.as_ref().is_some_and(|p| p.feed_life)
    }

    /// RF-SWITCH 4b: whether the plant pass culls the expansion for `view` (and so draws no
    /// cell of a slot the fine pass draws): it feeds life, the cull is on, the cords' reach is
    /// finite and the view sees one to [`crate::wgpu_backend::life_feed::CULL_LAPS`] laps. Otherwise
    /// it draws every cell, those slots' too.
    pub(super) fn culls_life(&self, view: &CoreView) -> bool {
        if !self.feeds_life() || !self.cull_life || !self.cord_reach.is_finite() {
            return false;
        }
        let laps = life_laps(view, self.world_size, self.wrap_z, 8.0 + 2.0 * self.cord_reach);
        !laps.is_empty() && laps.len() <= crate::wgpu_backend::life_feed::CULL_LAPS
    }

    /// The plant pass's group 1 for `ld` (render, compute), made again when its buffers
    /// changed (an expansion that grew them).
    fn feed_groups(&mut self, gpu: &Gpu, ld: &LifeDraw, cull: &wgpu::Buffer) -> Option<(wgpu::BindGroup, wgpu::BindGroup)> {
        let bufs = vec![
            ld.out.cells.clone(),
            ld.slots.clone(),
            ld.out.keys.clone(),
            ld.out.prev_keys.clone(),
            ld.out.rows.clone(),
            ld.out.row_of.clone(),
            ld.params.clone(),
            cull.clone(),
        ];
        if let Some((k, a, b)) = &self.life_groups
            && *k == bufs
        {
            return Some((a.clone(), b.clone()));
        }
        let pl = self.plant.as_ref().filter(|p| p.feed_life)?;
        let entries: Vec<(u32, wgpu::BindingResource<'_>)> =
            bufs.iter().enumerate().map(|(i, b)| (i as u32, b.as_entire_binding())).collect();
        let a = group(gpu, "core plant data (life feed)", &pl.data_layout, &entries);
        let b = group(gpu, "core plant data (life feed, compute)", &pl.compute_layout, &entries);
        drop(entries);
        self.life_groups = Some((bufs, a.clone(), b.clone()));
        Some((a, b))
    }

    /// FAR-COVER-2: the far draw's group 1: `ld`'s, with the far buffer `far` at binding 7.
    fn far_group(&mut self, gpu: &Gpu, ld: &LifeDraw, far: &wgpu::Buffer) -> Option<wgpu::BindGroup> {
        let bufs = vec![
            ld.out.cells.clone(),
            ld.slots.clone(),
            ld.out.keys.clone(),
            ld.out.prev_keys.clone(),
            ld.out.rows.clone(),
            ld.out.row_of.clone(),
            ld.params.clone(),
            far.clone(),
        ];
        if let Some((k, g)) = &self.far_group
            && *k == bufs
        {
            return Some(g.clone());
        }
        let pl = self.plant.as_ref().filter(|p| p.feed_life)?;
        let entries: Vec<(u32, wgpu::BindingResource<'_>)> =
            bufs.iter().enumerate().map(|(i, b)| (i as u32, b.as_entire_binding())).collect();
        let g = group(gpu, "core plant far blocks", &pl.data_layout, &entries);
        drop(entries);
        self.far_group = Some((bufs, g.clone()));
        Some(g)
    }

    /// RB-UNTANGLE-5 (Astra P2): **the renderer was replaced** (a detail zoom): the animal pass
    /// reads the new renderer's model cells (new models are put there), and takes its geometry
    /// (`s`, `rise`, `base`, the cords' reach) and the plants' supersample as a pass made for
    /// it would. The plant compute groups cached by the old renderer's buffers are let go
    /// (they could never be picked again: keyed by buffer identity). Everything else this
    /// pass reads of a renderer it takes each frame ([`VoxelRenderer::life_inputs`]).
    pub(super) fn rebind(&mut self, gpu: &Gpu, renderer: &VoxelRenderer) {
        let p = renderer.params();
        let (_, figure_pass, plant_pass) = renderer.life_inputs();
        self.fig_data = group(gpu, "core animal data", &self.data_layout, &[
            (0, figure_pass.models_buffer().as_entire_binding()),
            (1, self.fig_buffers[0].as_entire_binding()),
            (2, self.fig_buffers[1].as_entire_binding()),
            (3, self.fig_buffers[2].as_entire_binding()),
            (4, self.fig_buffers[3].as_entire_binding()),
        ]);
        self.plant_data_compute_groups.clear();
        self.release_hw_images();
        self.s = p.s;
        self.rise = p.rise;
        self.base = p.base;
        self.cord_reach = p.drape_cords.reach(p.s);
        let full = plant_pass.map_or(1, |pl| pl.motion().supersample.clamp(1, plants::MAX_SUPERSAMPLE));
        if full != self.plant_aa_full {
            // A cap in force stays in force (at most the new supersample).
            let capped = self.plant_aa < self.plant_aa_full;
            self.plant_aa_full = full;
            let aa = if capped { self.plant_aa.min(full) } else { full };
            if aa != self.plant_aa {
                self.plant_aa = aa;
                self.release_targets();
            }
        }
    }

    pub(super) fn fine_cull_bytes(&self) -> u64 {
        self.life_cull.as_ref().map_or(0, LifeCull::fine_bytes)
    }

    pub(super) fn release_fine_cull(&mut self) {
        if let Some(cull) = &mut self.life_cull { cull.release_fine(); }
    }

    /// FREE-CAM-OOM: drop the images, buffers and groups sized by the picture (made again on
    /// the next frame).
    pub(super) fn release_targets(&mut self) {
        if let Some(cull) = &mut self.life_cull { cull.release_depth(); }
        self.targets = None;
        self.job_plan = None;
        self.release_hw_images();
        self.fig_cube_answers = None;
    }

    /// Drop the groups that hold the old TLAS or depth targets alive.
    pub(super) fn release_hw_images(&mut self) {
        self.hw_images = None;
        #[cfg(feature = "rtx")]
        {
            self.fine_hw_images = None;
        }
    }

    /// FREE-CAM-OOM: draw the plants' visibility at no more than `cap` samples an axis
    /// (`None`: as configured); a change drops the targets.
    pub(super) fn cap_plant_aa(&mut self, cap: Option<u32>) {
        let aa = cap.map_or(self.plant_aa_full, |c| c.clamp(1, self.plant_aa_full));
        if aa != self.plant_aa {
            self.plant_aa = aa;
            self.release_targets();
        }
    }

    /// The plants' supersample drawn and as configured (1 and 1 without a plant pass).
    pub(super) fn plant_aa(&self) -> (u32, u32) {
        if self.plant.is_some() { (self.plant_aa, self.plant_aa_full) } else { (1, 1) }
    }

    /// Whether the plant pass draws (the core's walk then leaves the dry plant cells out).
    pub(super) fn draws_plants(&self) -> bool {
        self.plant.is_some()
    }

    fn ensure_targets(&mut self, gpu: &Gpu, size: (u32, u32), core: &CoreTargets<'_>) {
        // SENSOR: the sensor switched on or off (or its record made anew) binds the animal
        // layers' images again.
        if let Some(t) = self.targets.as_ref().filter(|t| t.size == size && t.generation == core.generation
            && t.sensor_bound.as_ref() != core.sensor)
        {
            let occluder = t.occluder.view.clone();
            let (fig_images, fig_images_core) = self.fig_images(gpu, &occluder, core);
            let t = self.targets.as_mut().unwrap();
            t.fig_images = fig_images;
            t.fig_images_core = fig_images_core;
            t.sensor_bound = core.sensor.cloned();
        }
        if let Some(t) = self.targets.as_mut().filter(|t| t.size == size && t.generation == core.generation) {
            if let Some(jobs) = self.job_plan.as_mut().and_then(|plan| plan.resize(gpu)) {
                // The base image and indirect arguments stay put. Rebind both
                // shade variants in record, just as for a changed fine arena.
                t.plant_jobs.jobs = jobs;
                self.fine_bound = None;
                self.hw_images = None;
            }
            return;
        }
        use wgpu::TextureFormat as F;
        // Both animal layers start as placeholders and fit this frame's visible tiles.
        let a_plan = super::layer_b::Plan::new();
        let b_plan = super::layer_b::Plan::new();
        let (a, b) = (layer(gpu, "A", a_plan.alloc), layer(gpu, "B", b_plan.alloc));
        self.serial += 1;
        let aa = self.plant_aa;
        let psize = if self.plant.is_some() { (size.0 * aa, size.1 * aa) } else { (1, 1) };
        let plant_ids = image(gpu, "core plant ids", psize, F::Rg32Uint, 1);
        let plant_depth = image(gpu, "core plant depth", psize, F::Depth32Float, 1);
        let occluder = image(gpu, "core occluder", size, occluder_format(), 1);
        let (fig_images, fig_images_core) = self.fig_images(gpu, &occluder.view, core);
        let comp_images = self.comp_group(gpu, &a, &b, core.surface);
        let dims = if self.plant.is_some() { size } else { (1, 1) };
        let pixels = (u64::from(dims.0) * u64::from(dims.1)).max(64);
        let cap = pixels * self.job_room.unwrap_or_else(|| plant_job_room(aa)).max(1);
        self.job_plan = (self.job_room.is_none() && cap > job_room::FLOOR_JOBS)
            .then(|| PlantJobPlan::new(gpu, cap));
        let jobs = self.job_plan.as_ref().map_or(cap, |plan| plan.room.jobs);
        let plant_jobs = plant_jobs(gpu, dims, jobs);
        self.fine_bound = None;
        self.targets = Some(Targets {
            size,
            generation: core.generation,
            a,
            a_plan,
            a_origin: (0, 0),
            b,
            b_plan,
            b_origin: (0, 0),
            plant_ids,
            plant_depth,
            occluder,
            fig_images,
            fig_images_core,
            sensor_bound: core.sensor.cloned(),
            comp_images,
            plant_images: None,
            plant_jobs,
        });
    }

    /// The animal layers' images: over the plants' `occluder`, and over the core's depth alone;
    /// SENSOR: each with the terrain's depth and this frame's sensor record (or its placeholder).
    fn fig_images(&self, gpu: &Gpu, occluder: &wgpu::TextureView, core: &CoreTargets<'_>) -> (wgpu::BindGroup, wgpu::BindGroup) {
        let tv = wgpu::BindingResource::TextureView;
        let [terrain, record] = sensor_bindings(core.depth, core.sensor.unwrap_or(&self.sensor_none));
        let [terrain2, record2] = sensor_bindings(core.depth, core.sensor.unwrap_or(&self.sensor_none));
        (group(gpu, "core animal images", &self.fig_images_layout, &[(16, tv(occluder)), terrain, record]),
         group(gpu, "core animal images", &self.fig_images_layout, &[(16, tv(core.depth)), terrain2, record2]))
    }

    /// The composite's images: layers `a` and `b`, the core's surface.
    fn comp_group(&self, gpu: &Gpu, a: &Layer, b: &Layer, surface: &wgpu::TextureView) -> wgpu::BindGroup {
        let tv = wgpu::BindingResource::TextureView;
        group(gpu, "core animal composite", &self.comp_layout, &[
            (20, tv(&a.colour.view)),
            (21, tv(&a.fig.view)),
            (22, tv(&a.depth.view)),
            (23, tv(&b.colour.view)),
            (24, tv(&b.fig.view)),
            (25, tv(&b.depth.view)),
            (26, tv(surface)),
            (27, tv(&a.emit.view)),
            (28, tv(&b.emit.view)),
        ])
    }

    /// Fit both animal layers with the shared rect planner. Rebind the composite only
    /// when an allocation changes; moving the rect alone needs no new texture or group.
    fn fit_layers(&mut self, gpu: &Gpu, needs: [super::layer_b::Need; 2], surface: &wgpu::TextureView) {
        let t = self.targets.as_mut().unwrap();
        let (a, origin) = t.a_plan.step(t.size, needs[0]);
        t.a_origin = origin;
        let (b, origin) = t.b_plan.step(t.size, needs[1]);
        t.b_origin = origin;
        if (a.is_some() || b.is_some()) && std::env::var_os("CUBARIUM_LAYER_A_TRACE").is_some() {
            for (name, need, plan, origin) in [("A", needs[0], t.a_plan, t.a_origin), ("B", needs[1], t.b_plan, t.b_origin)] {
                eprintln!("layer {name}: screen={:?} need={need:?} allocation={:?} origin={origin:?} extent={:?}",
                    t.size, plan.alloc, need.extent(t.size));
            }
        }
        if let Some(size) = a {
            t.a = layer(gpu, "A", size);
        }
        if let Some(size) = b {
            t.b = layer(gpu, "B", size);
        }
        if a.is_some() || b.is_some() {
            let t = self.targets.as_ref().unwrap();
            let comp = self.comp_group(gpu, &t.a, &t.b, surface);
            self.targets.as_mut().unwrap().comp_images = comp;
        }
    }

    pub(super) fn save_vine_feedback(&self, encoder: &mut wgpu::CommandEncoder, mask: &wgpu::Buffer) {
        self.counts.copy_and_clear_tail(encoder, mask);
    }

    fn upload_figures(&self, gpu: &Gpu, packed: &figures::Packed) {
        for (buffer, bytes) in self.fig_buffers.iter().zip(packed.core_bytes()) {
            if !bytes.is_empty() {
                gpu.queue.write_buffer(buffer, 0, bytes);
            }
        }
    }

    pub(super) fn plan_figures(&self, renderer: &VoxelRenderer, view: &CoreView, size: (u32, u32),
        tiles: Option<&mut super::layer_b::FigureTiles>, sun_pose: Option<figures::Packed>) -> FigureLayers {
        let (frame, models, _) = renderer.life_inputs();
        let sun_uploaded = sun_pose.is_some();
        let packed = sun_pose.unwrap_or_else(|| figures::pack_core(frame, self.s));
        let laps = life_laps(view, self.world_size, self.wrap_z, 48.0);
        let fine = self.fine.as_ref().filter(|f| f.draws_any());
        let needs = self.layer_needs(view, size, frame, &packed, fine, &laps, tiles, models.model_cells());
        FigureLayers { packed, sun_uploaded, laps, needs }
    }

    /// SENSOR: the figures of the chosen animals (`slots`: each slot's sim id) in this frame's
    /// animal passes, as (figure number, slot): a body-cube figure `fig` is `fig + 1`
    /// (`rcore_figure.wgsl`'s `vFig + 1`), a fine figure row `r` is the cube figures' count plus
    /// `r + 1` (`rcore_fine.wgsl`'s `vInfo.w`, its `before` [`figures::Packed::figs`]' count).
    pub(super) fn sensor_figures(&self, renderer: &VoxelRenderer, layers: &FigureLayers, slots: &[Option<u64>]) -> Vec<[u32; 2]> {
        let (frame, _, _) = renderer.life_inputs();
        let slot = |index: usize| frame.figures.get(index).and_then(|f| slots.iter().position(|&a| a == Some(f.id)));
        let packed = &layers.packed;
        let fine = self.fine.as_ref().filter(|f| f.draws_any());
        // A figure a fine model stands in for draws no fragment: it takes no pair, so 16 chosen
        // animals on fine models leave the map room for a level's or a hand-over's fade.
        let mut out: Vec<[u32; 2]> = (0..packed.figs.len() as u32)
            .filter(|&fig| !fine.is_some_and(|f| f.hides(packed.core_frame_index(fig))))
            .filter_map(|fig| slot(packed.core_frame_index(fig)).map(|s| [fig + 1, s as u32]))
            .collect();
        if let Some(fine) = fine {
            let before = packed.figs.len() as u32;
            out.extend(fine.fig_frame_indices()
                .filter_map(|(row, index)| slot(index as usize).map(|s| [before + row + 1, s as u32])));
        }
        // By slot (an animal keeps its slot while it stays chosen): if the map is still
        // outgrown, the same animals lose their pairs frame after frame, not whichever the
        // packing put last this frame (a patch flickering in and out).
        out.sort_by_key(|p| p[1]);
        out
    }

    /// SENSOR-RECT (counts): for each slot, whether its animal's cubes draw this frame (bit 1:
    /// a figure of the frame's not stood in for by a fine model) and a fine model does (bit 2).
    pub(super) fn sensor_drawn_by(&self, renderer: &VoxelRenderer, layers: &FigureLayers, slots: &[Option<u64>]) -> [u8; super::sensor::SLOTS] {
        let (frame, _, _) = renderer.life_inputs();
        let fine = self.fine.as_ref().filter(|f| f.draws_any());
        let mut by = [0u8; super::sensor::SLOTS];
        let slot = |index: usize| frame.figures.get(index).and_then(|f| slots.iter().position(|&a| a == Some(f.id)));
        for fig in 0..layers.packed.figs.len() as u32 {
            let index = layers.packed.core_frame_index(fig);
            if let Some(s) = slot(index).filter(|&s| s < by.len()) && !fine.is_some_and(|f| f.hides(index)) {
                by[s] |= 1;
            }
        }
        if let Some(f) = fine {
            for (_, index) in f.fig_frame_indices() {
                if let Some(s) = slot(index as usize).filter(|&s| s < by.len()) { by[s] |= 2; }
            }
        }
        by
    }

    /// SENSOR stage 2: each slot's animal (`slots`, sim ids) on screen this frame, as the
    /// screen box of what it is drawn with, or `None` off screen. SENSOR-RECT: the box the
    /// tile masks take ([`super::vine_bounds`]): while its cubes draw (no fine model hides
    /// them this frame), their cells boxed on each bone they hang from, posed by this frame's
    /// rows and settle, as an oriented box; and, where a fine model stands in for it, the
    /// levels of that model drawn this frame (both while a switch of model or level fades) the
    /// same way ([`super::fine::FinePass::figure_bounds`]), on every lap it is drawn on.
    /// SENSOR-RECT-2: each frame's rect holds that frame's fragments plus the reach, so an edge
    /// moving at a hand-over changes no pixel. Where a bound is not known (LIVE, skin weights
    /// that do not sum, a box past the eye, nothing found), the figure tiles' spheres grown by
    /// [`super::sensor::SPHERE_GROW`] stand in, as before.
    pub(super) fn sensor_boxes(&self, renderer: &VoxelRenderer, view: &CoreView, size: (u32, u32), layers: &FigureLayers,
        slots: &[Option<u64>], mut fine: Option<&mut super::fine::FinePass>) -> super::sensor::SlotBoxes {
        use super::layer_b::{Cover, Need};
        use super::vine_bounds::{ModelBounds, ProjectedBox};
        let (frame, models, _) = renderer.life_inputs();
        let cells = models.model_cells();
        let packed = &layers.packed;
        let mut needs = vec![Need::None; slots.len()];
        let mut far = Vec::new();
        let (grow, add) = super::sensor::SPHERE_GROW;
        let mut coarse = std::collections::HashMap::new();
        // As `sensor_drawn_by`: a figure a fine model draws this frame has no cubes drawn.
        let hidden = self.fine.as_ref().filter(|f| f.draws_any());
        for (tile, first, count, fig, is_b) in packed.core_draws() {
            let index = packed.core_frame_index(fig);
            let Some(f) = frame.figures.get(index) else { continue };
            let Some(slot) = slots.iter().position(|s| *s == Some(f.id)) else { continue };
            let Some(t) = (if is_b { f.b } else { Some(f.a) }) else { continue };
            let mut shapes = Vec::new();
            if !hidden.is_some_and(|h| h.hides(index)) {
                let settle = (t.pose[0].abs() + t.pose[1].abs()).max(t.pose[2].abs() + t.pose[3].abs());
                let cubes = coarse.entry((first, count))
                    .or_insert_with(|| cells.get(first as usize..(first + count) as usize).map(ModelBounds::coarse));
                shapes.push(cubes.as_ref().map_or(ProjectedBox::Full, |s| s.project(view, t.axes, packed.core_tile_bones(tile), settle)));
            }
            let mut known = true;
            if let Some(fp) = fine.as_deref_mut() {
                let rows = t.bones.and_then(|(first, n)| frame.bones.get(first as usize..(first + n) as usize));
                known = fp.figure_bounds(f.id, rows, |b, rows| shapes.push(b.project(view, t.axes, rows, 0.0))) != Some(false);
            }
            known &= !shapes.is_empty() && !shapes.iter().any(|s| matches!(s, ProjectedBox::Full));
            // SENSOR-TRIM-2: the animal is its copy on the lap nearest the eye; its copies on
            // the wrapped world's other laps are far off, and go to `far`, not into its box.
            let reach = packed.reach.get(tile as usize).copied();
            let nearest = reach.and_then(|(pos, _)| self.nearest_lap(view, &layers.laps, pos));
            for (lap, lap_z, base) in self.tile_laps(view, &layers.laps, reach) {
                let near = nearest.is_none_or(|n| n == (lap, lap_z));
                // SENSOR-TRIM: each shape's screen box, for a rect far wider than its animal
                // (the first shape is the cubes' while they draw, the rest a fine model's levels).
                if std::env::var_os("CUBARIUM_SENSOR_BOXES").is_some() {
                    let boxes: Vec<_> = shapes.iter().map(|s| s.screen(view, size, base)).collect();
                    eprintln!("sensor boxes: slot {slot} animal {} tile {tile} b {is_b} base {base:?} near {near} known {known} cubes {} shapes {boxes:?}",
                        f.id, !hidden.is_some_and(|h| h.hides(index)));
                }
                let need = if known {
                    shapes.iter().fold(Need::None, |n, s| n.union(s.screen(view, size, base)))
                } else {
                    let mut cover = Cover::new(size);
                    super::layer_b::tile_spheres(&t, &frame.bones, base, |c, r| cover.sphere(view, c, r * grow + add));
                    cover.need()
                };
                match need {
                    Need::Rect(b) if !near => far.push((slot, b)),
                    // A far copy's box is never the whole picture; if it were, it is kept.
                    n => needs[slot] = needs[slot].union(n),
                }
            }
        }
        super::sensor::SlotBoxes { near: needs, far }
    }

    /// SENSOR-TRIM-2: the lap of `laps` on which a tile anchored at `pos` is nearest the eye
    /// (in view or not: a tile whose nearest copy is out of view has only far copies on screen).
    fn nearest_lap(&self, view: &CoreView, laps: &[(i32, i32)], pos: [f32; 3]) -> Option<(i32, i32)> {
        let (w, _, d) = self.world_size;
        nearest_lap(laps, pos, view.eye, (w as f32, d as f32), self.wrap_z)
    }

    /// Each layer covers its drawn tiles' spheres on the draw loop's own laps, including
    /// fine replacements. Recomputed every frame so poses, movement and fades stay inside.
    fn layer_needs(
        &self,
        view: &CoreView,
        size: (u32, u32),
        frame: &figures::FigureFrame,
        packed: &figures::Packed,
        fine: Option<&super::fine::FineFrame>,
        laps: &[(i32, i32)],
        mut tiles: Option<&mut super::layer_b::FigureTiles>,
        models: &[figures::FigureVoxel],
    ) -> [super::layer_b::Need; 2] {
        let plans = self.targets.as_ref().filter(|t| t.size == size)
            .map_or([super::layer_b::Plan::new(); 2], |t| [t.a_plan, t.b_plan]);
        let mut covers = plans.map(|plan| super::layer_b::Cover::layer(size, plan));
        for (cover, full) in covers.iter_mut().zip([self.full_layer_a, self.full_layer_b]) {
            if full {
                cover.full();
            }
        }
        let tight = tiles.is_some() && super::super::mesh_core::geometry_vine_bounds();
        let mut model_bounds = std::collections::HashMap::new();
        for (tile, first, count, fig, is_b) in packed.core_draws() {
            let index = packed.core_frame_index(fig);
            if count == 0 || fine.is_some_and(|f| f.hides(index)) {
                continue;
            }
            let cover = &mut covers[usize::from(is_b)];
            if cover.is_full() && tiles.is_none() {
                continue;
            }
            let Some(t) = frame.figures.get(index).and_then(|f| if is_b { f.b } else { Some(f.a) }) else {
                cover.full();
                if let Some(t) = tiles.as_deref_mut() { t.add(super::layer_b::Need::Full); }
                continue;
            };
            let projected = tight.then(|| {
                let shape = model_bounds.entry((first, count)).or_insert_with(|| {
                    let cells = models.get(first as usize..(first + count) as usize)?;
                    Some(super::vine_bounds::ModelBounds::coarse(cells))
                });
                let settle = (t.pose[0].abs() + t.pose[1].abs()).max(t.pose[2].abs() + t.pose[3].abs());
                shape.as_ref().map_or(super::vine_bounds::ProjectedBox::Full, |s|
                    s.project(view, t.axes, packed.core_tile_bones(tile), settle))
            });
            for (_, _, base) in self.tile_laps(view, laps, packed.reach.get(tile as usize).copied()) {
                if let (Some(shape), Some(mask)) = (&projected, tiles.as_deref_mut()) {
                    mask.add(shape.screen(view, size, base));
                }
                if !cover.is_full() || (tiles.is_some() && !tight) {
                    super::layer_b::tile_spheres(&t, &frame.bones, base, |c, r| cover.figure_sphere(view, c, r, tiles.as_deref_mut().filter(|_| !tight)));
                }
            }
        }
        if let Some(f) = fine {
            for (cover, b) in covers.iter_mut().zip([false, true]) {
                for &(c, r) in f.spheres(b) {
                    if cover.is_full() {
                        break;
                    }
                    cover.sphere(view, c, r + if b { FIGURE_CULL_MARGIN } else { 0.0 });
                }
            }
            if let Some(tiles) = tiles.filter(|_| !tight) {
                // During a fine LOD/style transition B may carry another rig or
                // LIVE lattice. Its allocation can exceed its planned rectangle.
                if f.has_b() {
                    tiles.add(super::layer_b::Need::Full);
                } else {
                    for (c, r) in f.tile_spheres() {
                        let mut bound = super::layer_b::Cover::new(size);
                        bound.sphere(view, c, r);
                        tiles.add(bound.need());
                    }
                }
            }
        }
        covers.map(|c| c.need())
    }

    /// The laps a tile is drawn on (FAR-512: those its anchor `pos`, out to its `reach` and
    /// the margin, can be in view on; all when it has no reach or the cull is off), with
    /// its anchor on each lap.
    fn tile_laps<'a>(
        &self,
        view: &'a CoreView,
        laps: &'a [(i32, i32)],
        reach: Option<([f32; 3], f32)>,
    ) -> impl Iterator<Item = (i32, i32, [f32; 3])> + 'a {
        let (pos, reach) = reach.unwrap_or(([0.0; 3], f32::INFINITY));
        let (w, _, d) = self.world_size;
        let (wf, df) = (w as f32, d as f32);
        let x0 = pos[0] - wf * (pos[0] / wf).floor();
        // WRAP-RENDER: on a torus z wraps as x does.
        let z0 = if self.wrap_z { pos[2] - df * (pos[2] / df).floor() } else { pos[2] };
        let r = reach + FIGURE_CULL_MARGIN;
        let cull = r.is_finite() && self.cull_figure_laps;
        laps.iter().filter_map(move |&(lap, lap_z)| {
            let x = x0 + lap as f32 * wf;
            let z = z0 + lap_z as f32 * df;
            if cull {
                let (lo, hi) = ([x - r, pos[1] - r, z - r], [x + r, pos[1] + r, z + r]);
                if !crate::wgpu_backend::mesh_core::in_view_of(view, lo, hi) {
                    return None;
                }
            }
            Some((lap, lap_z, [x, pos[1], z]))
        })
    }

    pub(super) fn plant_occluder(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().filter(|_| self.plant_shade_drawn).map(|t| &t.occluder.view)
    }

    /// VRAM-LAYER-A: layer A's screen origin, size and bytes (with targets).
    pub(super) fn layer_a(&self) -> Option<((u32, u32), (u32, u32), u64)> {
        self.targets.as_ref().map(|t| (t.a_origin, t.a_plan.alloc, t.a.bytes()))
    }

    /// LAYER-B-RECT: layer B's screen origin, size and bytes (with targets).
    pub(super) fn layer_b(&self) -> Option<((u32, u32), (u32, u32), u64)> {
        self.targets.as_ref().map(|t| (t.b_origin, t.b_plan.alloc, t.b.bytes()))
    }

    /// Count plant and animal work from the next frame. The animal pipeline
    /// depends on the draw path selected in [`Life::record`].
    pub(super) fn set_counting(&mut self, gpu: &Gpu, on: bool) {
        self.counts.set(gpu, on);
        if on && self.vis_count.is_some() && self.vis_stats.is_none() {
            self.vis_stats = super::plant_why::VisStats::new(gpu);
        }
        // The detailed vine study counts actual fragment walks in one draw of each layer.
        if on && self.fig_stats.is_none() && !super::super::mesh_core::shade_read_study() {
            self.fig_stats = super::plant_why::VisStats::with(gpu, "animal layer statistics", super::figure_why::STAT_QUERIES);
        }
    }

    /// FIGURE-WHY: the last counted frame's animal layer statistics, where it drew them (a
    /// device with pipeline statistics, an animal or fine model drawn); waits on the GPU.
    pub(super) fn fig_stats(&self, gpu: &Gpu) -> Result<Option<super::figure_why::FigureStats>> {
        match (&self.fig_stats, self.fig_stats_drawn) {
            (Some(stats), true) => Ok(Some(super::figure_why::figure_stats(&stats.read_all(gpu)?))),
            _ => Ok(None),
        }
    }

    /// PLANT-WHY: the last counted frame's cell and far-block statistics, where it drew them
    /// (a device with pipeline statistics, plants under `FEED_LIFE`); waits on the GPU.
    pub(super) fn vis_stats(&self, gpu: &Gpu) -> Result<Option<super::plant_why::PlantStats>> {
        match (&self.vis_stats, self.stats_drawn) {
            (Some(stats), true) => stats.read(gpu).map(Some),
            _ => Ok(None),
        }
    }

    pub(super) fn reference_visibility(&self, gpu: &Gpu, plant: &str, cull: &str)
        -> Result<(wgpu::RenderPipeline, Option<LifeCull>)> {
        let pl = self.plant.as_ref().ok_or_else(|| anyhow!("capture needs the plant pass"))?;
        ensure!(pl.feed_life, "capture needs live GPU plants");
        // Main's plant pass at the fork had no far draw (it calls helpers the excerpt lacks).
        let source = plant_source_for(true)?.replacen(PLANT, plant, 1).replacen(PLANT_FAR, "", 1);
        gpu.validated("reference plant visibility", || {
            let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("reference plants"), source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let constants: Vec<_> = pl.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let [w, d, c] = &pl.vis_layouts;
            let vis = render_pipeline(gpu, "reference plant visibility", &[Some(w), Some(d), Some(c)], 64,
                (&module, "rcPlantVert", &constants), (&module, "rcPlantVis", &constants),
                &[plain(wgpu::TextureFormat::Rg32Uint)], true, 1);
            Ok((vis, Some(LifeCull::capture_reference(gpu, cull))))
        })
    }

    pub(super) fn swap_visibility(&mut self, other: &mut (wgpu::RenderPipeline, Option<LifeCull>)) {
        std::mem::swap(&mut self.plant.as_mut().unwrap().vis, &mut other.0);
        std::mem::swap(&mut self.life_cull, &mut other.1);
    }

    #[cfg(test)]
    pub(super) fn plant_sample_ids(&self) -> &wgpu::Texture {
        self.targets.as_ref().expect("plant targets").plant_ids.view.texture()
    }

    #[cfg(test)]
    pub(super) fn plant_figure_occluder(&self) -> &wgpu::Texture {
        self.targets.as_ref().expect("plant targets").occluder.view.texture()
    }

    #[cfg(test)]
    pub(super) fn cull_list(&self) -> &wgpu::Buffer {
        self.life_cull.as_ref().expect("plant cull").list()
    }

    /// FAR-512: the last frame's plant counters (`rcore_plant.wgsl`'s `PL_N_*`), with counting
    /// on; waits on the GPU.
    pub(super) fn work_counts(&self, gpu: &Gpu) -> Result<[u32; crate::wgpu_backend::work_count::WorkCounter::SLOTS]> {
        self.counts.read(gpu)
    }

    /// FAR-512: split the plant shade (its texels lit a texel a thread first: the same
    /// picture) or not (one pass, as before).
    pub(super) fn set_split_shade(&mut self, on: bool) {
        self.split_shade = on;
    }

    /// RC-LOD: plant cells under `under_px` pixels a texel are shaded as one box (0: off).
    /// RESOLVE-LEVELS: the picture size levels are chosen for ((0, 0): the target's).
    pub(super) fn set_lod_size(&mut self, size: (u32, u32)) {
        self.lod_size = size;
    }

    pub(super) fn set_plant_lod(&mut self, under_px: f32) {
        self.plant_lod = under_px;
    }

    /// RF-PLANT-COST: the plant cells the last frame's GPU cull listed on all its laps, or
    /// `None` where it did not run (waits on the GPU). For benches and tests.
    #[cfg(test)]
    pub(super) fn culled_cells(&self, gpu: &Gpu) -> Option<u64> {
        let laps = self.last_draws.plant_laps as usize;
        self.life_cull.as_ref().filter(|_| self.cull_life && laps > 0).and_then(|c| c.listed(gpu, laps).ok())
    }

    /// The plant shade (FAR-512's plan, arguments and jobs when `compute` is given, then the
    /// full-screen shade) over the visibility layer, with group 1 `data` (`compute` the same
    /// for the compute passes).
    #[allow(clippy::too_many_arguments)]
    fn shade_plants(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        pl: &PlantPipelines,
        hw: Option<&PlantHw<'_>>,
        world: &wgpu::BindGroup,
        core: &CoreTargets<'_>,
        size: (u32, u32),
        data: &wgpu::BindGroup,
        compute_data: Option<&wgpu::BindGroup>,
        push: &PlantPush,
        mark: &mut dyn FnMut(&mut wgpu::CommandEncoder, u32),
    ) {
        let t = self.targets.as_ref().unwrap();
        // Both image groups share the job buffers. Only the jobs and the composite
        // (which lights any overflow) need the TLAS when tracing.
        let plan_images = t.plant_images.as_ref().unwrap();
        let (images, job, composite) = match (hw, &self.hw_images) {
            (Some(h), Some((_, _, g))) => (g, &h.shade.job, &h.shade.pipeline),
            _ => (plan_images, &pl.job, &pl.shade),
        };
        let jobs = &t.plant_jobs;
        if let Some(compute_data) = compute_data {
            gpu.queue.write_buffer(&jobs.jobs, 0, bytemuck::cast_slice(&[0u32, 1, 1, 0]));
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("core plant plan"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&pl.plan);
                pass.set_immediates(0, bytemuck::bytes_of(push));
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, compute_data, &[]);
                pass.set_bind_group(2, &self.cam_group, &[]);
                pass.set_bind_group(3, plan_images, &[]);
                pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
            }
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("core plant arguments"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&pl.args);
                pass.set_immediates(0, bytemuck::bytes_of(push));
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, compute_data, &[]);
                pass.set_bind_group(2, &self.cam_group, &[]);
                pass.set_bind_group(3, plan_images, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            mark(encoder, 4);
            encoder.copy_buffer_to_buffer(&jobs.jobs, 0, &jobs.args, 0, 16);
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("core plant jobs"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(job);
                pass.set_immediates(0, bytemuck::bytes_of(push));
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, compute_data, &[]);
                pass.set_bind_group(2, &self.cam_group, &[]);
                pass.set_bind_group(3, images, &[]);
                pass.dispatch_workgroups_indirect(&jobs.args, 0);
            }
            mark(encoder, 5);
        } else {
            mark(encoder, 4);
            mark(encoder, 5);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("core plant shade"),
            color_attachments: &[
                Some(attachment(core.colour, None)),
                Some(attachment(&t.occluder.view, None)),
            ],
            ..Default::default()
        });
        pass.set_pipeline(composite);
        pass.set_bind_group(3, images, &[]);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, data, &[]);
        pass.set_bind_group(2, &self.cam_group, &[]);
        // The composite has no draw or lap of its own. Pass whether this picture
        // has a plan here so every pixel needn't read the same atomic counter.
        let mut shade = *push;
        shade.k[0] = i32::from(compute_data.is_some());
        pass.set_immediates(0, bytemuck::bytes_of(&shade));
        pass.draw(0..3, 0..1);
    }

    /// Record the plants, then the animals, over the core's colour; `mark(encoder, i)` after:
    /// 3 the plant cull, 2 the plants' visibility (FAR-512), 4 the shade's plan, 5 its jobs,
    /// 0 the plants, 1 the animals. Every mark is written once a frame, in that order.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &VoxelRenderer,
        world: &wgpu::BindGroup,
        view: &CoreView,
        size: (u32, u32),
        core: CoreTargets<'_>,
        layers: FigureLayers,
        hw: Option<PlantHw<'_>>,
        fine_hw: Option<fine_hw_sun::FineHw<'_>>,
        figure_sun: super::FigureSun,
        indexed_plant_quads: bool,
        far_cover: Option<plant_far::FarSettings>,
        mut mark: impl FnMut(&mut wgpu::CommandEncoder, u32),
    ) -> Result<()> {
        self.ensure_targets(gpu, size, &core);
        // FINE-PLANTS-3: the plant shade reads the grown plants' samples from the fine pass's
        // buffers (bound again when they are new), and the plants handing over this frame.
        let fine_now = self.fine.as_ref().filter(|f| f.draws_any());
        let fine_bufs = fine_now.map_or_else(|| self.fine_none.clone(), |f| f.arena.clone());
        // PLANT-MV: the velocity target where the picture has one (rebinding both shade groups
        // when it changes).
        let velocity = core.motion.as_ref().map_or(&self.velocity_none.view, |m| m.velocity).clone();
        if self.velocity_bound.as_ref() != Some(&velocity) {
            self.fine_bound = None;
            self.hw_images = None;
        }
        if self.fine_bound.as_ref() != Some(&fine_bufs)
            && let (Some(pl), Some(t)) = (&self.plant, self.targets.as_mut())
        {
            let tv = wgpu::BindingResource::TextureView;
            t.plant_images = Some(group(gpu, "core plant images", &pl.images_layout, &[
                (16, tv(&t.plant_ids.view)),
                (17, tv(core.depth)),
                (18, tv(core.surface)),
                (19, t.plant_jobs.jobs.as_entire_binding()),
                (20, wgpu::BindingResource::TextureView(&t.plant_jobs.base)),
                (PLANT_MOTION, tv(&velocity)),
                (40, fine_bufs.as_entire_binding()),
            ]));
            self.hw_images = None;
            self.fine_bound = Some(fine_bufs.clone());
            self.velocity_bound = Some(velocity.clone());
        }
        let handing: &[(u32, [f32; 2])] = fine_now.map_or(&[], |f| &f.handing);
        let hand_end = ((super::fine_sun::HAND_AT + super::fine_sun::HAND_WORDS) * 4) as u64;
        if (!handing.is_empty() || self.hand_listed != 0) && self.extra.size() >= hand_end {
            // NEAREST-COPY: the count, the words, then each one's fine copy's x, then its z.
            let mut words = Vec::with_capacity(3 * handing.len() + 1);
            words.push(handing.len() as u32);
            words.extend(handing.iter().map(|h| h.0));
            words.extend(handing.iter().map(|h| h.1[0].to_bits()));
            words.extend(handing.iter().map(|h| h.1[1].to_bits()));
            debug_assert!(words.len() <= super::fine_sun::HAND_WORDS);
            gpu.queue.write_buffer(&self.extra, (super::fine_sun::HAND_AT * 4) as u64, bytemuck::cast_slice(&words));
            self.hand_listed = handing.len() as u32;
        }
        let lod_size = if self.lod_size.0 > 0 && self.lod_size.1 > 0 { self.lod_size } else { size };
        // FAR-512: the hardware plant shade's group, made again for new structures or targets.
        if let Some(h) = &hw
            && self.hw_images.as_ref().is_none_or(|(k, l, _)| *k != (h.epoch, self.serial) || *l != h.shade.images_layout)
        {
            let t = self.targets.as_ref().unwrap();
            let tv = wgpu::BindingResource::TextureView;
            let g = group(gpu, "core plant images (hardware sun)", &h.shade.images_layout, &[
                (16, tv(&t.plant_ids.view)),
                (17, tv(core.depth)),
                (18, tv(core.surface)),
                (19, t.plant_jobs.jobs.as_entire_binding()),
                (20, wgpu::BindingResource::TextureView(&t.plant_jobs.base)),
                (PLANT_MOTION, tv(&velocity)),
                (40, fine_bufs.as_entire_binding()),
                (PLANT_TLAS, h.tlas.as_binding()),
            ]);
            self.velocity_bound = Some(velocity.clone());
            self.hw_images = Some(((h.epoch, self.serial), h.shade.images_layout.clone(), g));
        }
        let (w, _, d) = self.world_size;
        gpu.queue.write_buffer(&self.life_buffer, 0, &life_block(view, w, size));
        let mask = if self.test_all_glyphs { 0 } else { renderer.solid_plant_glyphs };
        let lod: Vec<u8> = [self.plant_lod, (mask & 65535) as f32, (mask >> 16) as f32, u8::from(self.cover_faces) as f32].iter().flat_map(|v| v.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.life_buffer, LIFE_LOD_AT, &lod);
        let bend: Vec<u8> = view.bend.row().iter().flat_map(|v| v.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.life_buffer, LIFE_BEND_AT, &bend);
        // PLANT-MV: the plant shade writes its pixels' motion where the picture has a velocity
        // target and the plants are the feed's with last picture's tips beside this picture's.
        let draw = self.life_draw.as_ref().filter(|_| self.feeds_life());
        let last_draw = self.last_draw.take();
        if let (Some(m), Some(ld)) = (&core.motion, draw) {
            // The sway moved since last picture when that picture drew the draw before this
            // one (its tips are the seventh plane); not at all when it drew this very draw.
            // Otherwise (a draw skipped, a cut, the first picture) the motion is not written.
            let sway = match (ld.previous, last_draw) {
                (_, Some((serial, _))) if serial == ld.serial => Some((0.0, ld.clock)),
                (Some(clock), Some((serial, _))) if serial + 1 == ld.serial => Some((1.0, clock)),
                _ => None,
            };
            if let Some((moved, clock)) = sway.filter(|_| m.history) {
                let mut rows: Vec<f32> = m.previous.iter().flatten().copied().collect();
                rows.extend(m.bend_prev);
                rows.extend([1.0, moved, clock, f32::from(m.still)]);
                rows.extend([m.jitter[0], m.jitter[1], 0.0, 0.0]);
                gpu.queue.write_buffer(&self.life_buffer, LIFE_MOTION_AT, bytemuck::cast_slice(&rows));
            } else {
                gpu.queue.write_buffer(&self.life_buffer, LIFE_MOTION_AT + 80, bytemuck::cast_slice(&[0.0f32; 4]));
            }
        } else if core.motion.is_some() || last_draw.is_some() {
            gpu.queue.write_buffer(&self.life_buffer, LIFE_MOTION_AT + 80, bytemuck::cast_slice(&[0.0f32; 4]));
        }
        self.last_draw = draw.filter(|_| core.motion.is_some()).map(|ld| (ld.serial, ld.clock));
        let (_, _, plant_pass) = renderer.life_inputs();
        // RF-LIFE: under FEED_LIFE the plant pass draws the GPU expansion, nothing without one.
        // RF-SWITCH: culled first on the GPU, each lap's cells that can be in view.
        let plant_laps = life_laps(view, self.world_size, self.wrap_z, 8.0 + 2.0 * self.cord_reach);
        let mut culled = None;
        let mut far_frame = None;
        let why = super::plant_why::PlantWhy::get();
        // CULL-SIZE: as a picture that is not counted takes it (a census runs the cull for its count).
        let cover_uncounted = core.cover_terrain && core.cover_wind.is_some() && layers.needs[0] != super::layer_b::Need::None && self.layer_b_study.is_none();
        let cover = cover_uncounted && !self.counts.on();
        let [plant_records, records] = fine_now.and_then(|f| f.cull_prefix(cover)).unwrap_or_default();
        // HIDDEN-CULL: the cull of every entry by itself takes layer A whenever it is drawn (its
        // cover bricks only where the cover's wind is known: without it they are kept; COVER-CULL:
        // off the picture with it, behind the terrain where `cover_terrain` says).
        let entry_cull = super::super::life_feed::entry_cull_on();
        let a_uncounted = layers.needs[0] != super::layer_b::Need::None && self.layer_b_study.is_none();
        let a_entries = a_uncounted && !self.counts.on();
        let cover_wind = core.cover_wind.is_some();
        let cover_terrain = core.cover_terrain;
        let feed = match self.life_draw.clone().filter(|_| self.feeds_life()) {
            Some(ld) => {
                let cull = self.life_cull.get_or_insert_with(|| {
                    LifeCull::for_visibility(gpu, &self.feed_pipes.as_ref().expect("warmed feed cull").cull)
                });
                cull.solid_glyphs = mask;
                if self.cull_life && ld.out.slots > 0 {
                    cull.set_indexed(gpu, indexed_plant_quads);
                    let (wf, df) = (w as f32, d as f32);
                    let wrap_z = self.wrap_z;
                    let offsets: Vec<[f32; 3]> = plant_laps
                        .iter()
                        .map(|&(lap, lap_z)| [lap as f32 * wf, 0.0, if wrap_z { lap_z as f32 * df } else { 0.0 }])
                        .collect();
                    // FAR-COVER-2: the far level's blocks first; the cull leaves out their cells.
                    // Lap and geometry probes are defined over the cell path.
                    let far = match (far_cover.filter(|_| why.keeps_visibility_culls()), self.far.as_mut()) {
                        (Some(settings), Some(fc)) => {
                            fc.counting = self.counts.on();
                            fc.record(gpu, encoder, &ld, view.view_proj, &offsets, lod_size.1 as f32, settings)
                        }
                        _ => None,
                    };
                    cull.set_far(far.as_ref().map(|(_, input)| input.clone()));
                    // RF-SWITCH 4a: a plant the fine pass draws is drawn once, by it
                    // (NEAREST-COPY: on the lap of its fine copy alone).
                    let hidden = self.fine.as_ref().map_or(&[][..], |f| &f.hidden_plants[..]);
                    cull.set_bend(view.bend.row());
                    cull.set_ring(wf, if wrap_z { df } else { 0.0 });
                    cull.set_fine_prefix(plant_records, core.cover_wind.unwrap_or_default());
                    let parallel = view.view_proj[..3].iter().all(|col| col[3] == 0.0);
                    cull.set_depth(gpu, core.depth, size, &ld, if parallel { view.rays.reach } else { 0.0 }, BIAS);
                    culled = cull.record(gpu, encoder, &ld, view.view_proj, &offsets, self.cord_reach, hidden).ok().flatten();
                    far_frame = far.filter(|_| culled.is_some()).map(|(frame, _)| (frame, far_cover.is_some_and(|s| s.fill)));
                }
                let list = cull.list().clone();
                self.feed_groups(gpu, &ld, &list).map(|g| (g, ld))
            }
            None => None,
        };
        // FAR-COVER-2: the far draw's group.
        let far_group = match (&far_frame, &feed) {
            (Some((frame, _)), Some((_, ld))) => self.far_group(gpu, ld, &frame.far),
            _ => None,
        };
        // The far cull still lists and counts blocks when a probe omits their draw.
        if let Some(fc) = self.far.as_mut() { fc.drew = far_group.is_some(); }
        let far_draw = far_group.as_ref().filter(|_| why.draws_coarse());
        mark(encoder, 3);
        let mut shade_marked = false;
        let mut planned = false;
        #[cfg(feature = "rtx")]
        if let (Some(fine), Some(fh)) = (&mut self.fine, &fine_hw) {
            fine.use_receiver_pipelines(&fh.pipes.fine, &fh.pipes.live);
        }
        let fine = self.fine.take().filter(|f| f.draws_any());
        let FigureLayers { packed, sun_uploaded, laps: fig_laps, needs } = layers;
        let fine_b = fine.as_ref().is_some_and(|f| f.has_b());
        let has_b = packed.core_has_b() || fine_b;
        self.fit_layers(gpu, needs, core.surface);
        // An unused layer can retain old contents: the composite must not read it.
        let [draw_a, draw_b] = needs.map(|n| n != super::layer_b::Need::None);
        let t = self.targets.as_ref().unwrap();
        self.counts.begin(gpu);
        let mut drew = LifeDraws::default();

        let counting = self.vis_count.as_ref().filter(|_| self.counts.on());
        let writes = counting.map(|_| image(gpu, "plant sample depth writes",
            (size.0 * self.plant_aa, size.1 * self.plant_aa), wgpu::TextureFormat::R16Float, 1));
        let count_depth = counting.map(|c| group(gpu, "counted terrain depth", &c.depth_layout,
            &[(17, wgpu::BindingResource::TextureView(core.depth))]));
        let colour = [
            Some(attachment(&t.plant_ids.view, Some(wgpu::Color::TRANSPARENT))),
            writes.as_ref().map(|im| attachment(&im.view, Some(wgpu::Color::TRANSPARENT))),
        ];
        let vis_targets = &colour[..if counting.is_some() { 2 } else { 1 }];

        // The plants. PLANT-WHY: the probe, and the wrap copy holding the eye.
        let eye_lap = (
            (view.eye[0] / w as f32).floor() as i32,
            if self.wrap_z { (view.eye[2] / d as f32).floor() as i32 } else { 0 },
        );
        let mut occluded = false;
        let mut stats_drawn = false;
        let mut fig_stats_drawn = false;
        let mut visible_a = None;
        // HIDDEN-CULL: the dynamic list's layer-A records as kept, and whether the draws read the
        // kept entries through the cull's list.
        let mut visible_dyn: Option<wgpu::Buffer> = None;
        let mut entry_remap = false;
        if let (Some(pl), Some(((data, compute), ld))) = (&self.plant, &feed) {
            // Only this picture's successful cull can have populated depth tiles.
            // A draw probe still filters the same fine records as the ordinary frame.
            let filter = culled.is_some() && counting.is_none() && why.keeps_visibility_culls()
                && super::figure_why::FigureWhy::get() == super::figure_why::FigureWhy::Off;
            #[cfg(test)]
            let filter = filter && self.cull_fine_plants;
            // CULL-SIZE: a census picture runs today's terrain cull as a picture that is not
            // counted runs it (the cover's records too), for the census's count alone: what it
            // keeps is never drawn with, and the counted picture draws every record.
            let census_records = fine.as_ref().filter(|f| f.has_census() && !entry_cull).and_then(|f| f.cull_prefix(cover_uncounted)).map_or(0, |r| r[1]);
            // HIDDEN-CULL: the census counts the cull of every entry by itself, as a picture that
            // is not counted runs it.
            if entry_cull
                && culled.is_some()
                && why.keeps_visibility_culls()
                && super::figure_why::FigureWhy::get() == super::figure_why::FigureWhy::Off
                && let Some(f) = fine.as_ref().filter(|f| f.has_census())
                && let Some(inputs) = f.entry_inputs(a_uncounted, cover_wind, cover_terrain)
                && let Some(cull) = &mut self.life_cull
                && let Some(kept) = cull.record_entries(gpu, encoder, ld, &inputs)
            {
                f.census_entry_cull(gpu, encoder, &kept);
            }
            if census_records != 0
                && culled.is_some()
                && why.keeps_visibility_culls()
                && super::figure_why::FigureWhy::get() == super::figure_why::FigureWhy::Off
                && let Some(f) = fine.as_ref()
                && let Some(inputs) = f.cull_sources()
                && let Some(cull) = &mut self.life_cull
                && let Some(kept) = cull.record_fine(gpu, encoder, ld, (census_records, inputs))
            {
                f.census_cull(gpu, encoder, inputs[0], kept, census_records);
            }
            let (visible, plant_records, records) = if entry_cull {
                // HIDDEN-CULL: the plants' records, layer A's and the dynamic list's, each entry
                // tested by itself; the draws read the kept ones through the cull's list.
                let run = fine.as_ref().filter(|_| filter).and_then(|f| f.entry_inputs(a_entries, cover_wind, cover_terrain)).and_then(|inputs| {
                    let counts = (inputs.plants, inputs.records);
                    let kept = self.life_cull.as_mut()?.record_entries(gpu, encoder, ld, &inputs)?;
                    Some((kept, counts))
                });
                match run {
                    Some((kept, (plants, records))) => {
                        visible_dyn = kept.dynamic.clone();
                        entry_remap = true;
                        (kept.main.filter(|_| records > 0), plants, records)
                    }
                    None => (None, 0, 0),
                }
            } else {
                let visible = if filter && records != 0 && let Some(inputs) = fine.as_ref().and_then(|f| f.cull_sources())
                    && let Some(cull) = &mut self.life_cull
                {
                    cull.record_fine(gpu, encoder, ld, (records, inputs)).cloned()
                } else { None };
                (visible, plant_records, records)
            };
            let visible = visible.as_ref();
            if records > plant_records {
                visible_a = visible.cloned();
            }
            #[cfg(test)]
            {
                let offset = 20 * u64::from(plant_records);
                self.culled_plant_args = visible.filter(|_| offset > 0).map(|args| (args.clone(), offset));
                self.culled_cover_args = visible_a.clone().map(|args| (args, offset, 20 * u64::from(records) - offset));
                self.culled_remap = fine.as_ref().filter(|_| entry_remap).map(|f| f.remap().clone());
            }
            // RF-LIFE: every cell the expansion wrote, its count on the GPU (`LifeDraw::args`),
            // on each lap the view sees; RF-SWITCH: each lap's culled list where the cull ran.
            let laps = &plant_laps;
            let wrap_z = self.wrap_z;
            let push = |(lap, lap_z): (i32, i32)| PlantPush {
                geom: [self.s as i32, self.rise as i32, self.base, w as i32],
                k: [0, self.plant_aa as i32, lap, if wrap_z { lap_z } else { d as i32 }],
                t: [ld.clock, ld.grow_s, BIAS, self.cord_reach],
                layer: [
                    (size.0 * self.plant_aa) as f32,
                    (size.1 * self.plant_aa) as f32,
                    size.0 as f32,
                    size.1 as f32,
                ],
            };
            // PLANT-WHY: the laps a probe draws (all of them unless one says otherwise).
            let drawn: Vec<bool> = laps.iter().map(|&l| why.draws_lap(l, eye_lap, laps)).collect();
            let far_vis = self.feed_pipes.as_ref().map(|p| &p.far_vis);
            let draw = |pass: &mut wgpu::RenderPass<'_>, far_pipe: Option<&wgpu::RenderPipeline>| {
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, data, &[]);
                pass.set_bind_group(2, &self.cam_group, &[]);
                if let Some(index) = culled.as_ref().and_then(|c| c.quads.as_ref()) {
                    pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint16);
                }
                for (j, &lap) in laps.iter().enumerate() {
                    if !drawn[j] {
                        continue;
                    }
                    let mut p = push(lap);
                    match &culled {
                        Some(c) => {
                            p.k[0] = j as i32;
                            pass.set_immediates(0, bytemuck::bytes_of(&p));
                            if c.quads.is_some() {
                                pass.draw_indexed_indirect(&c.args, c.indexed_args_offset(j));
                            } else {
                                pass.draw_indirect(&c.args, 16 * j as u64);
                            }
                        }
                        None => {
                            p.k[0] = -1;
                            pass.set_immediates(0, bytemuck::bytes_of(&p));
                            pass.draw_indirect(&ld.args, 0);
                        }
                    }
                }
                // FAR-COVER-2: the far blocks, every lap in one draw (`k.x`: fill).
                if let (Some(pipe), Some((frame, fill)), Some(group)) = (far_pipe, &far_frame, far_draw) {
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(1, group, &[]);
                    let mut p = push((0, 0));
                    p.k[0] = i32::from(*fill);
                    pass.set_immediates(0, bytemuck::bytes_of(&p));
                    pass.draw_indirect(&frame.args, 0);
                }
            };
            if let (Some(counter), Some(c)) = (counting, &culled) {
                let args = group(gpu, "counted plant draws", &counter.args_layout, &[(57, c.args.as_entire_binding())]);
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("count listed cells by projected size and species"), timestamp_writes: None,
                });
                pass.set_pipeline(&counter.census);
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, compute, &[]);
                pass.set_bind_group(2, &self.cam_group, &[]);
                pass.set_bind_group(3, &args, &[]);
                let groups = (ld.out.cells.size() / 16).div_ceil(256) as u32;
                let gx = groups.min(65535);
                for (j, &lap) in laps.iter().enumerate() {
                    if !drawn[j] {
                        continue;
                    }
                    let mut p = push(lap);
                    p.k[0] = j as i32;
                    pass.set_immediates(0, bytemuck::bytes_of(&p));
                    pass.dispatch_workgroups(gx, groups.div_ceil(gx), 1);
                }
            }
            // PLANT-WHY: query cell and far draws with their ordinary pipelines, then clear
            // and redraw with counters. Grown models share the layer after the query.
            if let Some(stats) = self.vis_stats.as_ref().filter(|_| counting.is_some()) {
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("core plant visibility (statistics)"),
                        color_attachments: &colour[..1],
                        depth_stencil_attachment: Some(depth_attachment(&t.plant_depth.view)),
                        ..Default::default()
                    });
                    pass.set_pipeline(&pl.vis);
                    stats.begin(&mut pass);
                    draw(&mut pass, far_vis);
                    pass.end_pipeline_statistics_query();
                }
                stats.resolve(encoder);
                stats_drawn = true;
            }
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("core plant visibility"),
                    color_attachments: vis_targets,
                    depth_stencil_attachment: Some(depth_attachment(&t.plant_depth.view)),
                    ..Default::default()
                });
                pass.set_pipeline(counting.map_or(&pl.vis, |c| &c.vis));
                if let Some(group) = &count_depth { pass.set_bind_group(3, group, &[]); }
                drew.plant_laps = laps.len() as u32;
                drew.plant_draws = drawn.iter().filter(|&&d| d).count() as u32 + u32::from(far_draw.is_some());
                draw(&mut pass, counting.map_or(far_vis, |c| c.far_vis.as_ref()));
                if let Some(f) = fine.as_ref().filter(|f| why.draws_fine() && f.has_plant_draws()) {
                    // The counted cell draw has a second target for its depth-write census.
                    // Continue with just the IDs and depth so grown plants still compete
                    // for the same samples, and the shade counts their light too.
                    if counting.is_some() {
                        drop(pass);
                        pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("core fine plant visibility (counted frame)"),
                            color_attachments: &[Some(attachment(&t.plant_ids.view, None))],
                            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                view: &t.plant_depth.view,
                                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                                stencil_ops: None,
                            }),
                            ..Default::default()
                        });
                    }
                    f.draw_plants(&mut pass, world, &self.cam_group, visible, entry_remap);
                }
            }
            // TRI-WHY: a census picture's grown plants counted over the finished plant layer and
            // the core's surface (nothing unless the fine frame carries a census).
            if let Some(f) = fine.as_ref().filter(|f| why.draws_fine() && f.has_plant_draws()) {
                let binds = super::fine::census::CensusBinds { world, cam: &self.cam_group, images: &t.fig_images_core };
                f.census_plants(gpu, encoder, &t.plant_depth.view, self.plant_aa, &binds);
            }
            if counting.is_some() {
                self.counts.indirect_instances(encoder, 12, &ld.args, 0);
                for j in 0..laps.len().min(super::super::life_feed::CULL_LAPS) {
                    let (args, index) = culled.as_ref().map_or((&ld.args, 0), |c| (&c.args, j));
                    if drawn[j] {
                        self.counts.indirect_instances(encoder, 16 + j, args, index);
                        // PLANT-WHY: each instance's vertices (every lap's draw asks the same).
                        self.counts.indirect_word(encoder, PLANT_VERTICES_SLOT, args, index, 0);
                    }
                }
            }
            mark(encoder, 2);
            let compute = self.split_shade.then_some(compute);
            planned = compute.is_some();
            self.shade_plants(gpu, encoder, pl, hw.as_ref(), world, &core, size, data, compute, &push((0, 0)), &mut mark);
            shade_marked = true;
            occluded = true;
        } else if let (Some(pl), Some(plants_in), false) = (&self.plant, plant_pass, self.feeds_life()) {
            let override_cells = fine.as_ref().and_then(|f| f.plant_cells.as_ref());
            let override_group = override_cells.zip(plants_in.core_buffers()).map(|((cells, _), (_, tips))| {
                group(gpu, "core plants with fine replacements", &plant_data_layout(gpu, false), &[
                    (0, cells.as_entire_binding()), (1, tips.as_entire_binding()),
                ])
            });
            let inputs = plants_in.core_inputs().map(|(data, n, aa, t, grow)| {
                (override_group.as_ref().unwrap_or(data), override_cells.map_or(n, |c| c.1), aa, t, grow)
            });
            let n = inputs.map_or(0, |i| i.1);
            let laps = life_laps(view, self.world_size, self.wrap_z, 8.0 + 2.0 * self.cord_reach);
            // WRAP-RENDER: k.w is the z lap on a torus (the depth on a ring, which the core's
            // plant pass does not read).
            let wrap_z = self.wrap_z;
            let push = |(lap, lap_z): (i32, i32)| PlantPush {
                geom: [self.s as i32, self.rise as i32, self.base, w as i32],
                k: [n as i32, self.plant_aa as i32, lap, if wrap_z { lap_z } else { d as i32 }],
                t: [
                    inputs.map_or(0.0, |i| i.3),
                    inputs.map_or(0.0, |i| i.4),
                    BIAS,
                    self.cord_reach,
                ],
                layer: [
                    (size.0 * self.plant_aa) as f32,
                    (size.1 * self.plant_aa) as f32,
                    size.0 as f32,
                    size.1 as f32,
                ],
            };
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("core plant visibility"),
                    color_attachments: vis_targets,
                    depth_stencil_attachment: Some(depth_attachment(&t.plant_depth.view)),
                    ..Default::default()
                });
                if let Some((data, n, ..)) = inputs.filter(|i| i.1 > 0) {
                    pass.set_pipeline(counting.map_or(&pl.vis, |c| &c.vis));
                    if let Some(group) = &count_depth { pass.set_bind_group(3, group, &[]); }
                    drew.plant_cells = n;
                    drew.plant_laps = laps.len() as u32;
                    pass.set_bind_group(0, world, &[0]);
                    pass.set_bind_group(1, data, &[]);
                    pass.set_bind_group(2, &self.cam_group, &[]);
                    // PLANT-CULL: on each lap only the blocks whose box can be in view, in the
                    // cells' order (the fine trial's own filtered cells have no blocks: all).
                    let blocks = plants_in.core_blocks().filter(|_| override_cells.is_none());
                    // NEAREST-COPY: and without the cells of the plants drawn fine on that lap.
                    let cuts = fine.as_ref().map_or(&[][..], |f| &f.plant_cuts[..]);
                    let (wf, df) = (w as f32, d as f32);
                    for &lap in &laps {
                        let cut = cuts.iter().find(|(l, _)| *l == (lap.0, if wrap_z { lap.1 } else { 0 })).map_or(&[][..], |(_, c)| &c[..]);
                        let ranges = match blocks {
                            Some((blocks, sway)) => {
                                let off = [lap.0 as f32 * wf, 0.0, if wrap_z { lap.1 as f32 * df } else { 0.0 }];
                                super::plant_cull::ranges(n, |b| {
                                    blocks.get(b).and_then(|b| b.bounds(off, sway, self.cord_reach)).is_none_or(
                                        |(lo, hi)| crate::wgpu_backend::mesh_core::in_view_of(view, lo, hi),
                                    )
                                })
                            }
                            None => vec![0..n],
                        };
                        let ranges = super::plant_cull::without(ranges, cut);
                        if ranges.is_empty() || !why.draws_lap(lap, eye_lap, &laps) {
                            continue;
                        }
                        pass.set_immediates(0, bytemuck::bytes_of(&push(lap)));
                        for r in ranges {
                            drew.plant_instances += u64::from(r.end - r.start);
                            drew.plant_vertices += 36 * u64::from(r.end - r.start);
                            drew.plant_draws += 1;
                            pass.draw(0..36, r);
                        }
                    }
                }
            }
            mark(encoder, 2);
            if let Some((data, ..)) = inputs {
                let fresh_compute;
                let compute_data = if !self.split_shade {
                    None
                } else if let Some((cells, _)) = override_cells {
                    // The fine pass hands over a fresh filtered cell buffer each frame: a one-off
                    // group, never cached (the cache would grow by one group a frame).
                    fresh_compute = plants_in.core_buffers().map(|(_, tips)| {
                        group(gpu, "plant data (compute)", &plant_data_compute_layout(gpu, false), &[
                            (0, cells.as_entire_binding()),
                            (1, tips.as_entire_binding()),
                        ])
                    });
                    fresh_compute.as_ref()
                } else {
                    let groups = &mut self.plant_data_compute_groups;
                    let slot = plants_in.core_buffers().map(|(cells, tips)| {
                        groups.iter().position(|(buffers, _)| {
                            &buffers[0] == cells && &buffers[1] == tips
                        }).unwrap_or_else(|| {
                            let data = group(gpu, "plant data (compute)", &plant_data_compute_layout(gpu, false), &[
                                (0, cells.as_entire_binding()),
                                (1, tips.as_entire_binding()),
                            ]);
                            groups.push(([cells.clone(), tips.clone()], data));
                            groups.len() - 1
                        })
                    });
                    slot.map(|i| &self.plant_data_compute_groups[i].1)
                };
                planned = compute_data.is_some();
                self.shade_plants(gpu, encoder, pl, hw.as_ref(), world, &core, size, data, compute_data, &push((0, 0)), &mut mark);
                shade_marked = true;
                occluded = true;
            }
        } else {
            mark(encoder, 2);
        }
        if planned && let Some(plan) = &mut self.job_plan {
            plan.counts.read(encoder, &t.plant_jobs.jobs);
        }
        if !shade_marked {
            mark(encoder, 4);
            mark(encoder, 5);
        }
        mark(encoder, 0);

        // The animals (and the FINE-VOXEL trial's models, after them in the same layers).
        if let Some(study) = &mut self.layer_b_study {
            study.observe(t, packed.figs.len(), has_b, fine_b);
        }
        if !packed.figs.is_empty() || fine.is_some() {
            // FIGURE-WHY: the probe (none unless `CUBARIUM_FIGURE_WHY` names one).
            let why = super::figure_why::FigureWhy::get();
            if why.uploads_coarse() {
                if !sun_uploaded {
                    self.upload_figures(gpu, &packed);
                }
                drew.figure_upload_bytes = packed.core_bytes().iter().map(|b| b.len() as u64).sum();
                for (at, bytes) in fine.as_ref().into_iter().flat_map(|f| f.fig_parts()) {
                    gpu.queue.write_buffer(&self.fig_buffers[1], (packed.figs.len() * 48) as u64 + at, bytes);
                    drew.figure_upload_bytes += bytes.len() as u64;
                }
            }
            #[cfg(feature = "rtx")]
            let fine_hw_group = if let Some(fh) = &fine_hw {
                fh.record_roots(gpu, encoder, world, &self.cam_group, if occluded { &t.occluder.view } else { core.depth },
                    (core.depth, core.sensor.unwrap_or(&self.sensor_none)), self.serial, occluded, (w, d), &mut self.fine_hw_images);
                self.fine_hw_images.as_ref().map(|g| &g.read)
            } else {
                None
            };
            #[cfg(not(feature = "rtx"))]
            let fine_hw_group: Option<&wgpu::BindGroup> = {
                let _ = &fine_hw;
                None
            };
            // Hybrid receivers always use their per-fragment draw, even in a counted round.
            #[cfg(feature = "rtx")]
            let (hybrid, cubes_hw) = match &fine_hw {
                Some(fh) => match &fh.pipes.variants {
                    Some(v) => (false, Some((&v.cubes_compute, &v.cubes_compute_layout, fh.tlas))),
                    None => (true, None),
                },
                None => (false, None),
            };
            #[cfg(not(feature = "rtx"))]
            let (hybrid, cubes_hw) = (false, None);
            let cubes = if !hybrid && figure_sun == super::FigureSun::PerCube {
                let draws: Vec<_> = packed.core_draws().filter_map(|(tile, first, count, fig, b)| {
                    (count != 0 && [draw_a, draw_b][usize::from(b)]
                        && !fine.as_ref().is_some_and(|f| f.hides(packed.core_frame_index(fig)))
                        && self.tile_laps(view, &fig_laps, packed.reach.get(tile as usize).copied()).next().is_some())
                        .then_some((tile, first, count))
                }).collect();
                record_cube_sun(gpu, encoder, &self.fig_cubes, cubes_hw, &mut self.fig_cube_answers, world,
                    &self.fig_data, &self.cam_group, if occluded { &t.occluder.view } else { core.depth },
                    (core.depth, core.sensor.unwrap_or(&self.sensor_none)), packed.tiles.len(), draws.into_iter())
            } else {
                None
            };
            mark(encoder, 6);
            let (ox, oy) = t.b_origin;
            // A per-cube request can fall back to the fragment path. Choose the
            // counting variant only after we know which draw will actually run.
            #[cfg(feature = "rtx")]
            let hw_layer = fine_hw.as_ref().zip(fine_hw_group).map(|(fh, images)| (&fh.pipes.figures, images));
            #[cfg(not(feature = "rtx"))]
            let hw_layer: Option<(&Arc<FigureLayer>, &wgpu::BindGroup)> = None;
            let (figure_layer, images) = if let Some(cubes) = &cubes {
                (&self.fig_cubes.layer, &cubes.images)
            } else if let Some(hw) = hw_layer {
                hw
            } else {
                (&self.fig_layer, if occluded { &t.fig_images } else { &t.fig_images_core })
            };
            // FIGURE-WHY: a counted frame first draws the layers as the timed frames do (their
            // pipelines, under statistics queries by layer and model kind), then again with the
            // counting build, which clears and redraws every sample: the same layers. Only the
            // last drawing is tallied.
            let stats = self.fig_stats.as_ref().filter(|_| self.counts.on());
            let rounds: &[bool] = if stats.is_some() { &[false, true] } else { &[self.counts.on()] };
            let mut written = [false; super::figure_why::STAT_QUERIES as usize];
            for (round, &counted) in rounds.iter().enumerate() {
                let tally = round + 1 == rounds.len();
                let stats = stats.filter(|_| !counted);
                for (layer, b, origin, draw) in [(&t.a, false, t.a_origin, draw_a), (&t.b, true, t.b_origin, draw_b)] {
                    if !draw {
                        continue;
                    }
                    let layer_pipeline = figure_layer.pipeline(gpu, counted && !hybrid)?;
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some(if b { "core animals B" } else { "core animals A" }),
                        color_attachments: &[
                            Some(attachment(&layer.colour.view, Some(wgpu::Color::TRANSPARENT))),
                            Some(attachment(&layer.fig.view, Some(wgpu::Color::TRANSPARENT))),
                            Some(attachment(&layer.emit.view, Some(wgpu::Color::TRANSPARENT))),
                        ],
                        depth_stencil_attachment: Some(depth_attachment(&layer.depth.view)),
                        ..Default::default()
                    });
                    // The screen viewport shifted to the layer's origin; fragments add the
                    // same offset when reading the full-screen occluder.
                    pass.set_viewport(-(origin.0 as f32), -(origin.1 as f32), size.0 as f32, size.1 as f32, 0.0, 1.0);
                    if let Some(s) = stats {
                        s.begin_at(&mut pass, super::figure_why::stat_query(b, false));
                        written[super::figure_why::stat_query(b, false) as usize] = true;
                    }
                    pass.set_pipeline(layer_pipeline);
                    pass.set_bind_group(0, world, &[0]);
                    pass.set_bind_group(1, &self.fig_data, &[]);
                    pass.set_bind_group(2, &self.cam_group, &[]);
                    pass.set_bind_group(3, images, &[]);
                    if tally {
                        drew.figure_laps = fig_laps.len() as u32;
                        let (w, h) = if b { t.b_plan.alloc } else { t.a_plan.alloc };
                        drew.figure_layer_px[usize::from(b)] = u64::from(w) * u64::from(h);
                    }
                    for (tile, first, count, fig, is_b) in packed.core_draws() {
                        if is_b != b || count == 0 {
                            continue;
                        }
                        if fine.as_ref().is_some_and(|f| f.hides(packed.core_frame_index(fig))) {
                            if tally {
                                drew.figure_hidden_instances += u64::from(count);
                            }
                            continue;
                        }
                        // FAR-512: only the laps the tile's cells can reach in view (its anchor on
                        // the lap, out to its reach and a margin for the pose and bones).
                        let mut in_view = 0;
                        for (lap, lap_z, at) in self.tile_laps(view, &fig_laps, packed.reach.get(tile as usize).copied()) {
                            in_view += 1;
                            // FIGURE-WHY: how far, as the pixels a world voxel spans there.
                            let px = super::fine::px_per_voxel(view, lod_size, at);
                            if !why.draws_coarse() || !why.draws_at(px) {
                                continue;
                            }
                            let push = FigurePush {
                                k: [tile as i32, fig as i32, lap, lap_z],
                                atlas: [origin.0 as f32, origin.1 as f32,
                                    cubes.as_ref().map_or(0, |c| c.offsets[tile as usize]) as f32, 0.0],
                            };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            for drawn in why.coarse_draws(first, count).into_iter().flatten() {
                                if tally {
                                    let n = u64::from(drawn.end - drawn.start);
                                    drew.figure_draws += 1;
                                    drew.figure_instances += n;
                                    drew.figure_instances_by_band[super::figure_why::band(px)] += n;
                                }
                                pass.draw(0..36, drawn);
                            }
                        }
                        if tally {
                            drew.figure_culled_instances += u64::from(count) * (fig_laps.len() - in_view) as u64;
                        }
                    }
                    if let Some(s) = stats {
                        pass.end_pipeline_statistics_query();
                        s.begin_at(&mut pass, super::figure_why::stat_query(b, true));
                        written[super::figure_why::stat_query(b, true) as usize] = true;
                    }
                    if let Some(f) = fine.as_ref().filter(|_| why.draws_fine()) {
                        // The hybrid or hardware-sun fine receivers take the terrain-ray images.
                        let images = match fine_hw_group {
                            Some(images) => images,
                            None if occluded => &t.fig_images,
                            None => &t.fig_images_core,
                        };
                        f.draw(&mut pass, b, world, &self.cam_group, images, packed.figs.len() as u32, origin, visible_a.as_ref(),
                            visible_dyn.as_ref(), entry_remap);
                    }
                    if stats.is_some() {
                        pass.end_pipeline_statistics_query();
                    }
                }
                if let Some(s) = stats {
                    s.resolve_some(encoder, &written);
                    fig_stats_drawn = true;
                }
            }
            // TRI-WHY: a census picture's layer-A entries counted over the layer's finished
            // depth (nothing unless the fine frame carries a census).
            if let Some(f) = fine.as_ref().filter(|_| draw_a && why.draws_fine()) {
                let binds = super::fine::census::CensusBinds {
                    world, cam: &self.cam_group, images: if occluded { &t.fig_images } else { &t.fig_images_core },
                };
                f.census_layer_a(gpu, encoder, &t.a.depth.view, t.a_origin, size, packed.figs.len() as u32, &binds);
            }
            // CULL-SIZE: the census picture's practical cull tests, against its finished depth
            // (nothing unless the fine frame carries a census).
            if let Some(f) = fine.as_ref().filter(|f| f.has_census() && why.draws_fine()) {
                let ld = feed.as_ref().map(|(_, ld)| ld);
                let parallel = view.view_proj[..3].iter().all(|col| col[3] == 0.0);
                let (wf, df) = (w as f32, d as f32);
                let tests = super::fine::census::CensusTests {
                    view_proj: view.view_proj,
                    slots: ld.map_or((0, 0), |ld| (ld.out.slots, ld.out.slot_cap)),
                    tips: ld.map(|ld| &ld.slots),
                    bend: view.bend.row(),
                    ring: [wf, if self.wrap_z { df } else { 0.0 }, plant_records as f32, core.cover_wind.unwrap_or_default()],
                    depth: [size.0 as f32, size.1 as f32, if parallel { view.rays.reach } else { 0.0 }, BIAS],
                    terrain: core.depth,
                    plants: if occluded { &t.occluder.view } else { core.depth },
                };
                f.census_tests(gpu, encoder, &tests);
            }
            let coverage = core.figure_coverage.map(|v| attachment(v, Some(wgpu::Color::TRANSPARENT)));
            let targets = [Some(attachment(core.colour, None)), coverage];
            let count = if core.figure_coverage.is_some() { 2 } else { 1 };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core animal composite"),
                color_attachments: &targets[..count],
                ..Default::default()
            });
            pass.set_pipeline(&self.fig_composite[count - 1]);
            pass.set_bind_group(1, &self.fig_data, &[]);
            pass.set_bind_group(2, &self.cam_group, &[]);
            pass.set_bind_group(3, &t.comp_images, &[]);
            let push = FigurePush {
                k: [i32::from(draw_b), ox as i32, oy as i32, i32::from(draw_a)],
                atlas: [t.a_origin.0 as f32, t.a_origin.1 as f32, 0.0, 0.0],
            };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            pass.draw(0..3, 0..1);
        } else {
            if let Some(mask) = core.figure_coverage {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("empty temporal figure coverage"),
                    color_attachments: &[Some(attachment(mask, Some(wgpu::Color::TRANSPARENT)))],
                    ..Default::default()
                });
            }
            mark(encoder, 6);
        }
        mark(encoder, 1);
        if let (Some(count), Some(writes)) = (counting, writes) {
            count.sum(gpu, encoder, &writes.view, &self.counts, (size.0 * self.plant_aa, size.1 * self.plant_aa));
        }
        self.counts.finish(encoder);
        self.plant_shade_drawn = occluded;
        self.last_draws = drew;
        self.stats_drawn = stats_drawn;
        self.fig_stats_drawn = fig_stats_drawn;
        Ok(())
    }
}

fn attachment(view: &wgpu::TextureView, clear: Option<wgpu::Color>) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: clear.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
            store: wgpu::StoreOp::Store,
        },
    }
}

fn depth_attachment(view: &wgpu::TextureView) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::camera::CoreCamera;
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    /// FAR-512: the plant passes with the hardware's sun (the shade, its split's plan and jobs).
    #[cfg(feature = "rtx")]
    #[test]
    fn the_hardware_sun_plant_shader_validates() {
        validate(&plant_hw_source().unwrap());
        shader::assert_wrap_specialises(&plant_hw_source().unwrap());
        validate(&plant_hw_source_for(true).unwrap());
    }

    #[test]
    fn the_life_feed_plant_shader_validates() {
        validate(&plant_source_for(true).unwrap());
        validate(&crate::wgpu_backend::life_feed::cull_source());
        validate(&plant_far::source());
        validate(include_str!("plant_vis_count.wgsl"));
        shader::assert_wrap_specialises(&plant_source_for(true).unwrap());
    }

    #[test]
    fn the_life_shaders_validate() {
        validate(&figure_source().unwrap());
        validate(&plant_source().unwrap());
        shader::assert_wrap_specialises(&figure_source().unwrap());
        shader::assert_wrap_specialises(&plant_source().unwrap());
    }

    /// RF-PLANT-COST: the split shade has room for a job for every sample a pixel has (a
    /// pixel lights at most one texel a sample), up to the cap, and never less than one.
    #[test]
    fn a_pixel_has_room_for_a_job_a_sample_up_to_the_cap() {
        for aa in 0..=6u32 {
            let samples = u64::from(aa * aa);
            let room = plant_job_room(aa);
            assert!(room >= 1, "aa {aa}: room for at least one job");
            assert!(room <= PLANT_JOB_ROOM_MAX, "aa {aa}: room {room} past the cap");
            assert!(room >= samples.min(PLANT_JOB_ROOM_MAX), "aa {aa}: room {room} for {samples} samples");
            assert!(room <= samples.max(1), "aa {aa}: room {room} past the {samples} samples a pixel has");
        }
    }

    const SIZE: (u32, u32) = (1920, 1080);
    const WORLD: (u32, u32, u32) = (640, 128, 96);

    #[test]
    fn a_close_view_sees_one_lap_and_a_view_at_the_seam_two() {
        let mid = CoreCamera::perspective([320.0, 40.0, 48.0], 0.0, 40.0, 35.0, 60.0).view(SIZE);
        assert_eq!(laps(&mid, SIZE, WORLD, 8.0), 0..1);
        let seam = CoreCamera::perspective([2.0, 40.0, 48.0], 0.0, 40.0, 35.0, 60.0).view(SIZE);
        assert_eq!(laps(&seam, SIZE, WORLD, 8.0), -1..1);
    }

    #[test]
    fn a_view_down_the_ring_sees_every_lap_its_rays_reach() {
        // Looking along +x, low, from the first lap: the rays run on round the ring.
        let along = CoreCamera::perspective([320.0, 40.0, 48.0], 90.0, 10.0, 35.0, 200.0).view(SIZE);
        let r = laps(&along, SIZE, WORLD, 8.0);
        assert!(r.start <= 0 && r.end >= 2, "{r:?}");
        // A view that misses the world sees none.
        let sky = CoreCamera::perspective([320.0, 400.0, 48.0], 0.0, 5.0, 10.0, 10.0).view(SIZE);
        assert!(laps(&sky, SIZE, WORLD, 0.0).is_empty());
    }

    #[test]
    fn the_life_block_measures_the_cores_view_depth() {
        // The block's depth row and its clip-depth inverse give the core's view depth: along
        // the forward axis from the eye (perspective) or along the ray from its origin plane.
        let cams = [
            CoreCamera::perspective([300.0, 40.0, 50.0], 30.0, 35.0, 35.0, 120.0),
            CoreCamera::orthographic([300.0, 40.0, 50.0], 200.0, 50.0, 90.0),
        ];
        for cam in cams {
            let view = cam.view(SIZE);
            let b = life_block(&view, 640, SIZE);
            let f = |i: usize| f32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
            let row = [f(16), f(17), f(18), f(19)];
            let ndc = [f(28), f(29), f(30), f(31)];
            let p = [310.0f32, 30.0, 45.0];
            let q = view.project(p, SIZE).unwrap();
            let (o, d) = view.rays.at([q[0], q[1]]);
            let t = (0..3).map(|i| (p[i] - o[i]) * d[i]).sum::<f32>();
            let want = t * (0..3).map(|i| d[i] * view.forward[i]).sum::<f32>();
            let got = row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3];
            assert!((got - want).abs() < 1e-2 * want.abs().max(1.0), "{got} vs {want}");
            let lin = if ndc[0] > 0.5 { ndc[2] / (q[2] - ndc[1]) } else { q[2] * ndc[3] };
            assert!((lin - want).abs() < 2e-2 * want.abs().max(1.0), "{lin} vs {want}");
        }
    }

    /// LIFE-TESTS: the depth row and the clip-depth inverse give the core's view depth (`t`
    /// along the unit ray times the ray's share of the forward axis, as `rcore.wgsl` writes
    /// it) for views from every side, level to straight down, both projections, at points
    /// over the picture and near to far along each ray. (A view looking straight down or
    /// along an axis has forward terms that are zero: dividing by the wrong one is caught.)
    #[test]
    fn the_life_block_measures_view_depth_from_every_side() {
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut checked = 0;
        for yaw in [0.0f32, 33.0, 90.0, 180.0, 270.0] {
            for pitch in [5.0f32, 45.0, 90.0] {
                for cam in [
                    CoreCamera::perspective([300.0, 40.0, 50.0], yaw, pitch, 35.0, 120.0),
                    CoreCamera::orthographic([300.0, 40.0, 50.0], yaw, pitch, 200.0),
                ] {
                    let view = cam.view(SIZE);
                    let b = life_block(&view, 640, SIZE);
                    let f = |i: usize| f32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
                    let (row, ndc) = ([f(16), f(17), f(18), f(19)], [f(28), f(29), f(30), f(31)]);
                    for (qx, qy) in [(0.05f32, 0.05f32), (0.5, 0.5), (0.95, 0.3), (0.2, 0.9)] {
                        let (o, d) = view.rays.at([qx * SIZE.0 as f32, qy * SIZE.1 as f32]);
                        for t in [5.0f32, 60.0, 400.0] {
                            let p = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
                            let want = t * dot(d, view.forward);
                            let at = format!("yaw {yaw} pitch {pitch} at ({qx}, {qy}) t {t}");
                            let got = dot([row[0], row[1], row[2]], p) + row[3];
                            assert!((got - want).abs() < 1e-2 + 1e-4 * want.abs(), "{at}: depth row gives {got}, want {want}");
                            let z = view.project(p, SIZE).expect("in front")[2];
                            let lin = if ndc[0] > 0.5 { ndc[2] / (z - ndc[1]) } else { z * ndc[3] };
                            assert!((lin - want).abs() < 1e-2 + 2e-3 * want.abs(), "{at}: clip depth {z} gives {lin}, want {want}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 5 * 3 * 2 * 4 * 3);
    }
}
