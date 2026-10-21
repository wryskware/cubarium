//! **SKY-PLANES: the lit tier's sky plane baked on the GPU** (`shaders/sky_bake.wgsl`).
//!
//! The plane is the CPU's (`crates/cubarium/src/sink/gpu/light.rs`, `sky_plane_until`) byte
//! for byte: the host hands over the fan as whole-cell step offsets and the byte of every set
//! of escaping rays, both computed from the CPU's own f64 arithmetic, so the kernel only
//! decides which rays escape, in integers. This module is the dispatch and the read-back; what
//! the tables hold, and why they are exact, is the host's (`light.rs`, `FanSteps`).
//!
//! The work goes in dispatches of [`CHUNK_WORDS`] words (four cells a word), a few to a
//! submission, each submission waited for before the next: the desktop shares this GPU, and no
//! submission holds it for long. The bake is given up between submissions when asked.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use super::Gpu;

const SOURCE: &str = include_str!("../../shaders/sky_bake.wgsl");

/// Words (four plane cells each) one dispatch fills.
pub const CHUNK_WORDS: u32 = 16 * 1024;
/// Dispatches per submission.
const CHUNKS_PER_SUBMIT: u32 = 8;
/// One record of the dispatch parameters, at the uniform offset alignment.
const PARAM_STRIDE: u64 = 256;
/// How long one submission may take before the bake is given up as failed.
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The fan as the kernel reads it.
pub struct SkyBakeTables<'a> {
    /// Every ray's steps, one after another: the sample's offset in whole cells from the ray's
    /// origin cell, `(dx, dy, dz, 0)` (`dy` from the face's row, so at least 1).
    pub steps: &'a [[i32; 4]],
    /// Each ray's `(first step, steps, 0, 0)` in `steps`.
    pub rays: &'a [[u32; 4]; 17],
    /// The plane byte of every escape mask (bit `r` set: ray `r` escapes), four to a word,
    /// low byte first: `2^17` bytes.
    pub lut: &'a [u32],
}

/// The bake's pipeline, built once per device.
pub struct GpuSkyBake {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl GpuSkyBake {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        gpu.validated("the sky bake's pipeline", || {
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("sky bake"),
                source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
            });
            let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sky bake"),
                entries: &[
                    storage(0, true),
                    storage(1, true),
                    storage(2, true),
                    storage(3, true),
                    storage(4, false),
                    wgpu::BindGroupLayoutEntry {
                        binding: 5,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: wgpu::BufferSize::new(32),
                        },
                        count: None,
                    },
                ],
            });
            let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sky bake"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("sky bake"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("bake"),
                compilation_options: Default::default(),
                cache: gpu.disk_cache.as_ref().map(|c| &c.cache),
            });
            Ok(Self { pipeline, layout })
        })
    }

    /// Bake the plane of a `dims` world whose solid cells are `solid` (world order,
    /// `Config::index`, a bit a cell, low bit first) and whose highest solid row is `top`,
    /// into `out` (one byte a cell, plane order). `Ok(false)`: `cancel` was set and `out` is
    /// untouched. An error (a device that cannot hold the buffers, a failed submission) leaves
    /// `out` untouched too: the caller bakes on the CPU.
    #[allow(clippy::too_many_arguments)]
    pub fn bake(
        &self,
        gpu: &Gpu,
        dims: (u32, u32, u32),
        solid: &[u32],
        top: Option<u32>,
        tables: &SkyBakeTables<'_>,
        out: &mut [u8],
        cancel: &AtomicBool,
    ) -> Result<bool> {
        gpu.validated("the sky bake", || self.bake_inner(gpu, dims, solid, top, tables, out, cancel))
    }

    #[allow(clippy::too_many_arguments)]
    fn bake_inner(
        &self,
        gpu: &Gpu,
        dims: (u32, u32, u32),
        solid: &[u32],
        top: Option<u32>,
        tables: &SkyBakeTables<'_>,
        out: &mut [u8],
        cancel: &AtomicBool,
    ) -> Result<bool> {
        let (w, h, d) = dims;
        let n = u64::from(w) * u64::from(h) * u64::from(d);
        ensure!(n > 0 && n <= u64::from(u32::MAX), "a world of {n} cells");
        ensure!(out.len() as u64 == n, "one plane byte per cell");
        ensure!(solid.len() as u64 == n.div_ceil(32), "one solid bit per cell");
        ensure!(tables.lut.len() == (1 << 17) / 4, "a byte for every escape mask");
        let words = n.div_ceil(4) as u32;
        let plane_bytes = u64::from(words) * 4;
        let limits = gpu.device.limits();
        let biggest = plane_bytes.max(solid.len() as u64 * 4).max(tables.steps.len() as u64 * 16);
        if biggest > u64::from(limits.max_storage_buffer_binding_size) || biggest > limits.max_buffer_size {
            bail!("the sky bake's {biggest} B buffer is over this device's limits");
        }
        let chunks = words.div_ceil(CHUNK_WORDS);
        let storage = |label: &str, bytes: &[u8]| {
            let b = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (bytes.len() as u64).max(16).next_multiple_of(4),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&b, 0, bytes);
            b
        };
        let solid_buf = storage("sky bake solid", bytemuck::cast_slice(solid));
        let steps_buf = storage("sky bake steps", bytemuck::cast_slice(tables.steps));
        let rays_buf = storage("sky bake rays", bytemuck::cast_slice(tables.rays.as_slice()));
        let lut_buf = storage("sky bake lut", bytemuck::cast_slice(tables.lut));
        let plane = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sky bake plane"),
            size: plane_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sky bake read-back"),
            size: plane_bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sky bake params"),
            size: PARAM_STRIDE * u64::from(chunks),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut records = vec![0u8; (PARAM_STRIDE * u64::from(chunks)) as usize];
        let top = top.map_or(-1, |t| t as i32);
        for c in 0..chunks {
            let first = c * CHUNK_WORDS;
            let count = CHUNK_WORDS.min(words - first);
            let vals: [u32; 8] = [w, h, d, top as u32, first, count, 0, 0];
            let at = (u64::from(c) * PARAM_STRIDE) as usize;
            records[at..at + 32].copy_from_slice(bytemuck::cast_slice(&vals));
        }
        gpu.queue.write_buffer(&params, 0, &records);
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky bake"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: solid_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: steps_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: rays_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: lut_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: plane.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &params,
                        offset: 0,
                        size: wgpu::BufferSize::new(32),
                    }),
                },
            ],
        });
        // Off the frame thread (the sky worker's own): these waits are on this bake's own
        // submissions and are not the frame path's (`Gpu::wait` counts those).
        let wait = |submission| {
            gpu.device
                .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(SUBMIT_TIMEOUT) })
                .context("waiting for the sky bake")
        };
        let mut c = 0;
        let mut last = None;
        while c < chunks {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let mut encoder = gpu.encoder("sky bake");
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("sky bake"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                for k in c..(c + CHUNKS_PER_SUBMIT).min(chunks) {
                    pass.set_bind_group(0, &group, &[(u64::from(k) * PARAM_STRIDE) as u32]);
                    let count = CHUNK_WORDS.min(words - k * CHUNK_WORDS);
                    pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
                }
            }
            c = (c + CHUNKS_PER_SUBMIT).min(chunks);
            if c == chunks {
                encoder.copy_buffer_to_buffer(&plane, 0, &readback, 0, plane_bytes);
            }
            let submission = gpu.queue.submit([encoder.finish()]);
            wait(submission.clone())?;
            last = Some(submission);
        }
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        wait(last.context("no submission")?)?;
        {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("sky bake read-back: {e:?}"))?;
            out.copy_from_slice(&bytes[..out.len()]);
        }
        readback.unmap();
        Ok(true)
    }
}
