//! **WALK-SKIP**: the fixed walk starts each pixel's ray past the empty air in front of it.
//!
//! The slab walk (`voxel_main.wgsl`) steps through the depth slabs front to back, and at
//! 1080p nearly all of its steps (31.4 of 32.4 a pixel, `runs/fixed-walk-2026-10-23/`) read
//! cells that are wholly empty. An all-zero texel does nothing in the walk: no colour, no
//! transmission, no water, no vine, no plant, no pose search. So a walk started at the first
//! slab whose cells its ray can meet anything in draws the same picture: the same first hit,
//! the same shading, the same end slab.
//!
//! The map is per column `(x, z)`: one past the highest cell whose texel holds anything
//! ([`column_height`]), and per column `x` and block of eight slabs the highest of those.
//! Its source is the voxel volume on the GPU itself: after each frame's uploads a compute
//! pass (`walk_skip.wgsl`) rebuilds the columns of the brick footprints the upload wrote
//! ([`footprints`]), so the map is current under every edit the volume sees (dig, build,
//! growth, water, animals) with nothing new from the packer. Its upload is the footprint list
//! alone: 4 bytes per distinct `(bx, bz)` among the written bricks (a whole-volume upload
//! lists every footprint), and the pass reads at most `H` texels per column of those
//! footprints. A frame that drops its encoder, or uploads with the walk off (the free camera's
//! upload-only frames), leaves the map stale and the next walking frame rebuilds all of it.
//!
//! The free camera's brick hierarchy (`rcore_bricks.wgsl`) is a per-brick occupancy pyramid
//! for its rays; the walk needs a column's height along one axis, which the pyramid holds only
//! to brick precision, and the fixed view does not run the render core. This map is exact per
//! column and costs the walk at most `D / 8 + 8` word loads a pixel.
#![forbid(unsafe_code)]

use super::Gpu;
use super::upload::Upload;
use crate::voxel::{BRICK, Carried, VoxelTexel, brick_dims};
use anyhow::Result;

/// Slabs a block word of the map covers: one brick's depth, so a footprint's block words
/// are its own.
pub const BLOCK: u32 = BRICK;

/// Workgroups a dispatch row holds (`walk_skip.wgsl`'s `ROW`).
const ROW: u32 = 65535;

/// `CUBARIUM_WALK_SKIP=0` or `=1`: a diagnostic override of `[render] walk_skip` for every
/// renderer of the process (measurement arms of one binary). Unset or anything else: none.
pub fn env_override() -> Option<bool> {
    static ON: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("CUBARIUM_WALK_SKIP").as_deref() {
        Ok("0") => Some(false),
        Ok("1") => Some(true),
        _ => None,
    })
}

/// Words in the map of a `width × depth` volume: the column heights, then the block words.
pub fn map_words(width: u32, depth: u32) -> usize {
    width as usize * depth as usize + width as usize * depth.div_ceil(BLOCK) as usize
}

/// One past the highest `y` of column `(x, z)` whose texel is not all zero, or 0 for an empty
/// column. `cells` in texture order, `(z · height + y) · width + x`.
pub fn column_height(cells: &[VoxelTexel], width: u32, height: u32, x: u32, z: u32) -> u32 {
    (0..height)
        .rev()
        .find(|&y| cells[((z * height + y) * width + x) as usize].0 != [0; 4])
        .map_or(0, |y| y + 1)
}

/// Every brick footprint of the volume, `bx | bz << 16`.
pub fn all_footprints(width: u32, depth: u32) -> Vec<u32> {
    let (bw, _, bd) = brick_dims(width, 1, depth);
    (0..bd).flat_map(|bz| (0..bw).map(move |bx| bx | bz << 16)).collect()
}

/// The footprints `(bx, bz)` of the bricks an upload carried, each once, `bx | bz << 16`:
/// every footprint for a whole volume.
pub fn footprints(carried: &Carried, width: u32, height: u32, depth: u32) -> Vec<u32> {
    if carried.full {
        return all_footprints(width, depth);
    }
    let (bw, bh, _) = brick_dims(width, height, depth);
    let mut out: Vec<u32> = carried
        .bricks
        .iter()
        .map(|&b| (b % bw) | (b / (bw * bh)) << 16)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// What the compute pass does, on the CPU: rebuild the map's columns and block words of
/// `footprints` from `cells`. For tests, and the definition the shader follows.
pub fn update_map(map: &mut [u32], cells: &[VoxelTexel], width: u32, height: u32, depth: u32, footprints: &[u32]) {
    let blocks = (width * depth) as usize;
    for &f in footprints {
        let (bx, bz) = (f & 0xFFFF, f >> 16);
        for x in bx * BRICK..((bx + 1) * BRICK).min(width) {
            let mut top = 0;
            for z in bz * BRICK..((bz + 1) * BRICK).min(depth) {
                let t = column_height(cells, width, height, x, z);
                map[(z * width + x) as usize] = t;
                top = top.max(t);
            }
            map[blocks + (bz * width + x) as usize] = top;
        }
    }
}

/// The whole map of `cells`.
pub fn build_map(cells: &[VoxelTexel], width: u32, height: u32, depth: u32) -> Vec<u32> {
    let mut map = vec![0; map_words(width, depth)];
    update_map(&mut map, cells, width, height, depth, &all_footprints(width, depth));
    map
}

/// `walkStart` of `voxel_main.wgsl`, on the CPU: the first slab the ray `k = base - py - 1`
/// of column `x` can meet a cell in, or the slab the plain walk's loop ends at (the first with
/// `k - z · rise < 0`, or `depth`) where it meets none.
pub fn walk_start(map: &[u32], width: u32, depth: u32, s: u32, rise: u32, x: u32, k: i32) -> i32 {
    if k < 0 {
        return 0;
    }
    let (w, d, s, rise, x) = (width as i32, depth as i32, s as i32, rise as i32, x as i32);
    let last = d.min(k / rise + 1);
    let blocks = w * d;
    let mut b = 0;
    loop {
        let b0 = b * BLOCK as i32;
        if b0 >= last {
            break;
        }
        let bt = map[(blocks + b * w + x) as usize] as i32;
        if bt > 0 && k < bt * s + (b0 + BLOCK as i32).min(d) * rise {
            for zs in b0..(b0 + BLOCK as i32).min(last) {
                let t = map[(zs * w + x) as usize] as i32;
                if t > 0 && k < t * s + (zs + 1) * rise {
                    return zs;
                }
            }
        }
        b += 1;
    }
    last
}

/// The map on the GPU, the pass that keeps it, and the walk's bind group that reads it.
pub(super) struct WalkSkip {
    map: wgpu::Buffer,
    list: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    pipeline: wgpu::ComputePipeline,
    compute: wgpu::BindGroup,
    dims: (u32, u32, u32),
    /// The volume changed in a frame that did not keep the map: rebuild all of it.
    stale: bool,
    /// Footprints uploaded this frame, waiting for [`WalkSkip::record`].
    pending: u32,
}

impl WalkSkip {
    pub fn new(gpu: &Gpu, cells: &wgpu::TextureView, dims: (u32, u32, u32)) -> Self {
        let (w, _, d) = dims;
        let map = super::upload::buffer(
            gpu,
            "walk skip map",
            (map_words(w, d) * 4) as u64,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let list = super::upload::buffer(
            gpu,
            "walk skip footprints",
            ((all_footprints(w, d).len() + 1) * 4) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        let storage = |binding, read_only, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = gpu.cached_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("walk skip map (walk)"),
            entries: &[storage(0, true, wgpu::ShaderStages::FRAGMENT)],
        });
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("walk skip map (walk)"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: map.as_entire_binding() }],
        });
        let compute_layout = gpu.cached_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("walk skip pass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                storage(1, false, wgpu::ShaderStages::COMPUTE),
                storage(2, true, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let compute = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("walk skip pass"),
            layout: &compute_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(cells) },
                wgpu::BindGroupEntry { binding: 1, resource: map.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: list.as_entire_binding() },
            ],
        });
        let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("walk skip"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/walk_skip.wgsl").into()),
        });
        let pipeline_layout = gpu.cached_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("walk skip pass"),
            bind_group_layouts: &[Some(&compute_layout)],
            immediate_size: 0,
        });
        let pipeline = crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some("walk skip pass"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: gpu.disk_pipeline_cache(),
        });
        Self { map, list, layout, group, pipeline, compute, dims, stale: true, pending: 0 }
    }

    /// The walk's group 1 layout: the map, read-only.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The walk's group 1.
    pub fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }

    /// The volume changed where the map was not kept (an upload-only frame), or a frame that
    /// kept it was dropped: the next frame that keeps it rebuilds all of it.
    pub fn invalidate(&mut self) {
        self.stale = true;
        self.pending = 0;
    }

    /// The footprint list this frame's pass rebuilds, into the frame's upload: what
    /// `written` (the volume's upload this frame, if any) carried, or every footprint while
    /// the map is stale. Nothing when neither.
    pub fn stage(&mut self, writer: &mut Upload<'_>, encoder: &mut wgpu::CommandEncoder, written: Option<&Carried>) -> Result<()> {
        let (w, h, d) = self.dims;
        let list = if self.stale {
            all_footprints(w, d)
        } else if let Some(carried) = written {
            footprints(carried, w, h, d)
        } else {
            return Ok(());
        };
        if list.is_empty() {
            return Ok(());
        }
        let mut words = Vec::with_capacity(list.len() + 1);
        words.push(list.len() as u32);
        words.extend_from_slice(&list);
        writer.bytes(encoder, &self.list, 0, bytemuck::cast_slice(&words))?;
        self.pending = list.len() as u32;
        self.stale = false;
        Ok(())
    }

    /// The pass over this frame's footprints, after the uploads and before the walk.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let n = std::mem::take(&mut self.pending);
        if n == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("walk skip map"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.compute, &[]);
        pass.dispatch_workgroups(n.min(ROW), n.div_ceil(ROW), 1);
    }

    /// Device bytes of the map and the footprint list.
    pub fn bytes(&self) -> u64 {
        self.map.size() + self.list.size()
    }

    /// Ring bytes a frame's footprint list can take: the whole list.
    pub fn list_bytes(dims: (u32, u32, u32)) -> u64 {
        ((all_footprints(dims.0, dims.2).len() + 1) * 4) as u64
    }

    /// The map as the GPU holds it (tests and diagnostics; waits for the device).
    pub fn read_map(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let size = self.map.size();
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("walk skip map readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("walk skip map readback");
        encoder.copy_buffer_to_buffer(&self.map, 0, &read, 0, size);
        let submission = gpu.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        read.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
        rx.recv_timeout(std::time::Duration::from_secs(10))??;
        let words = bytemuck::cast_slice::<u8, u32>(&read.slice(..).get_mapped_range()?).to_vec();
        read.unmap();
        let (w, _, d) = self.dims;
        Ok(words[..map_words(w, d)].to_vec())
    }
}

#[cfg(test)]
#[path = "walk_skip_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "walk_skip_gpu_tests.rs"]
mod gpu_tests;
