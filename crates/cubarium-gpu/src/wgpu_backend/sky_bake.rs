//! **SKY-PLANES: the lit tier's sky plane baked on the GPU** (`shaders/sky_bake.wgsl`).
//!
//! The plane is the CPU's (`crates/cubarium/src/sink/gpu/light.rs`, `sky_plane_until`) byte
//! for byte: the host hands over the fan as whole-cell step offsets and the byte of every set
//! of escaping rays, both computed from the CPU's own f64 arithmetic, so the kernel only
//! decides which rays escape, in integers. This module is the dispatch and the read-back; what
//! the tables hold, and why they are exact, is the host's (`light.rs`, `FanSteps`).
//!
//! **SKY-BAKE-BOUND (2026-10-21)**: the work is cut by what it costs, not by words. A cell's
//! cost is the fan: up to every ray's every step, so a tall world's dispatch of a fixed number
//! of cells could hold the GPU for seconds, and on 10-21 one such submission outran its wait
//! and the device was lost. [`plan_dispatches`] bounds each dispatch's loop steps (at most
//! `cell_steps`, from `[light] sky_bake_cell_steps`), counting for each plane row the most steps
//! the kernel's loops can take there (the fan cut short where it climbs above the highest
//! solid row or leaves the world's depth). Each dispatch is a submission of its own, waited for
//! before the next: the desktop shares this GPU, and no submission holds it for long. The bake
//! is given up between submissions when asked, and at the first wait that times out or device
//! that is lost: the device is then marked faulted ([`Gpu::fault`]) and nothing more is
//! submitted to it. Which words a dispatch fills never changes a byte of the plane.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use super::Gpu;

pub(crate) const SOURCE: &str = concat!(include_str!("../../shaders/sky_bake.wgsl"), "\n", include_str!("../../shaders/sky_fan.wgsl"));

/// `[light] sky_bake_cell_steps` by default: the kernel loop steps one dispatch may take at
/// most ([`plan_dispatches`]). Sized for a few milliseconds a dispatch on a mid-range GPU: a
/// step is a broadcast table load, a wrapped index and a solid-bit load (about 50 lane
/// instructions), so a 28-SM card at ~1.8 GHz and a third of its peak does about 4·10⁷ steps a
/// millisecond, and 2²⁷ steps is about 3.5 ms (about 1 ms on an RTX 5080).
pub const CELL_STEPS_DEFAULT: u64 = 1 << 27;
/// Invocations (words) a workgroup holds: `@workgroup_size(64)` in the kernel.
const WORKGROUP: u32 = 64;
/// How long one submission may take before the bake is given up and the device marked faulted.
const SUBMIT_TIMEOUT: Duration = Duration::from_secs(10);

/// The words `first..first + count` one dispatch fills (four plane cells a word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dispatch {
    pub first: u32,
    pub count: u32,
}

/// For each `T` in `0..n`, the first `k` with `values[k] > T` (`values.len()` where none is).
fn first_above(values: impl Iterator<Item = i64>, n: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(n);
    let mut len = 0u32;
    for (k, v) in values.enumerate() {
        // Every `T` below `v` not yet answered has its first `k` here.
        while (out.len() as i64) < v.min(n as i64) {
            out.push(k as u32);
        }
        len = k as u32 + 1;
    }
    out.resize(n, len);
    out
}

/// **The most loop steps a cell of each plane row can cost the kernel**, row `z · h + y` (the
/// plane's own order, `(z · h + y) · w + x`, so a row's `w` cells cost the same).
///
/// A cell costs 1 (its own solid test and byte) and, where its foot is under the highest solid
/// row `top`, each ray's steps up to the one at which `escapes` returns at the latest: the first
/// whose sample is above `top` (or above the world, which is higher) or out of the world's
/// depth (never, on a torus: `wrap_z`, WRAP-RENDER, where a sample past the depth wraps round
/// it and only the top ends a ray). A solid, or open sky over `top`, ends a ray or the cell
/// sooner, never later, so this is an upper bound on every terrain with this `top`, and exactly
/// the cost where nothing is solid under it.
pub fn row_costs(dims: (u32, u32, u32), wrap_z: bool, top: Option<u32>, steps: &[[i32; 4]], rays: &[[u32; 4]; 17]) -> Vec<u64> {
    let (_, h, d) = (dims.0 as usize, dims.1 as usize, dims.2 as usize);
    let Some(top) = top else { return vec![1; h * d] };
    let top = top as usize;
    // Per ray: its steps, the first step above each height over the foot, and the first out
    // of depth from each slab (the lowest of the first under 0 and the first at or past `d`).
    let fan: Vec<(u64, Vec<u32>, Vec<u32>)> = rays
        .iter()
        .map(|&[first, len, _, _]| {
            let ray = &steps[first as usize..(first + len) as usize];
            let above = first_above(ray.iter().map(|s| i64::from(s[1])), h);
            let under = first_above(ray.iter().map(|s| -i64::from(s[2])), d);
            let past = first_above(ray.iter().map(|s| i64::from(s[2])), d);
            let out = (0..d).map(|z| if wrap_z { u32::MAX } else { under[z].min(past[d - 1 - z]) }).collect();
            (u64::from(len), above, out)
        })
        .collect();
    let mut costs = Vec::with_capacity(h * d);
    for z in 0..d {
        for y in 0..h {
            let foot = y.max(1) - 1;
            let mut cost = 1u64;
            if foot < top {
                for (len, above, out) in &fan {
                    let stop = above[top - foot].min(out[z]);
                    cost += (*len).min(u64::from(stop) + 1);
                }
            }
            costs.push(cost);
        }
    }
    costs
}

/// **The plane's cells priced by [`row_costs`]**, for cutting a bake by a budget of loop steps:
/// the whole bake's runs of words ([`plan_dispatches`], and RF-WORLD's resident bake one frame
/// at a time) and its region rows.
pub(crate) struct PlaneCosts {
    w: u64,
    n: u64,
    /// [`row_costs`], row `z · h + y`.
    rows: Vec<u64>,
    /// The cost of the cells before each row.
    before: Vec<u64>,
}

impl PlaneCosts {
    pub(crate) fn new(dims: (u32, u32, u32), wrap_z: bool, top: Option<u32>, steps: &[[i32; 4]], rays: &[[u32; 4]; 17]) -> Self {
        let (w, h, d) = (u64::from(dims.0), u64::from(dims.1), u64::from(dims.2));
        let rows = row_costs(dims, wrap_z, top, steps, rays);
        let mut before = Vec::with_capacity(rows.len() + 1);
        let mut sum = 0u64;
        before.push(0);
        for c in &rows {
            sum += c * w;
            before.push(sum);
        }
        PlaneCosts { w, n: w * h * d, rows, before }
    }

    /// Row `z · h + y`'s cost a cell.
    pub(crate) fn row(&self, row: usize) -> u64 {
        self.rows[row]
    }

    /// The cost of the cells before cell `i`.
    fn upto(&self, i: u64) -> u64 {
        let row = (i / self.w) as usize;
        if row >= self.rows.len() { *self.before.last().unwrap_or(&0) } else { self.before[row] + (i % self.w) * self.rows[row] }
    }

    /// Cells in the plane.
    pub(crate) fn cells(&self) -> u64 {
        self.n
    }

    /// Words of four cells in the plane.
    pub(crate) fn words(&self) -> u64 {
        self.n.div_ceil(4)
    }

    /// The cost of words `s..e`.
    pub(crate) fn cost(&self, s: u64, e: u64) -> u64 {
        let cell = |word: u64| (word * 4).min(self.n);
        self.upto(cell(e)) - self.upto(cell(s))
    }

    /// The end of the longest run of words from `s` (below [`Self::words`]) that costs at most
    /// `budget` and holds at most `max_words`: at least one word, whatever it costs.
    pub(crate) fn next_end(&self, s: u64, budget: u64, max_words: u64) -> u64 {
        // The last end in `s + 1..=hi` within the budget (costs only grow with the end).
        let (mut lo, mut hi) = (s + 1, self.words().min(s + max_words.max(1)));
        if self.cost(s, lo) <= budget {
            while lo < hi {
                let mid = lo + (hi - lo).div_ceil(2);
                if self.cost(s, mid) <= budget { lo = mid } else { hi = mid - 1 }
            }
        }
        lo
    }
}

/// **The bake cut into dispatches of at most `cell_steps` loop steps** ([`row_costs`]), each
/// at most `max_words` words, in order: every word of a `dims` world's plane in exactly one,
/// each as long as the budget lets it be. A word that costs more than the budget on its own (a
/// budget under four cells' fans) is a dispatch of its own.
pub fn plan_dispatches(
    dims: (u32, u32, u32),
    wrap_z: bool,
    top: Option<u32>,
    steps: &[[i32; 4]],
    rays: &[[u32; 4]; 17],
    cell_steps: u64,
    max_words: u32,
) -> Vec<Dispatch> {
    if u64::from(dims.0) * u64::from(dims.1) * u64::from(dims.2) == 0 {
        return Vec::new();
    }
    let costs = PlaneCosts::new(dims, wrap_z, top, steps, rays);
    let words = costs.words();
    let mut plan = Vec::new();
    let mut s = 0u64;
    while s < words {
        let e = costs.next_end(s, cell_steps, u64::from(max_words));
        plan.push(Dispatch { first: s as u32, count: (e - s) as u32 });
        s = e;
    }
    plan
}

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
    /// WRAP-RENDER: the world wraps in z (a torus). A ray's sample past the depth wraps round
    /// it (the CPU's `ray_escapes_torus`) instead of escaping.
    pub wrap_z: bool,
}

/// The bake's pipeline, built once per device.
pub struct GpuSkyBake {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    /// The loop steps one dispatch may take ([`plan_dispatches`]).
    cell_steps: u64,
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
            let pipeline = crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some("sky bake"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("bake"),
                compilation_options: Default::default(),
                cache: gpu.disk_pipeline_cache(),
            });
            Ok(Self { pipeline, layout, cell_steps: CELL_STEPS_DEFAULT })
        })
    }

    /// This bake with dispatches of at most `cell_steps` loop steps (`[light]
    /// sky_bake_cell_steps`; at least 1).
    pub fn with_cell_steps(mut self, cell_steps: u64) -> Self {
        self.cell_steps = cell_steps.max(1);
        self
    }

    /// Bake the plane of a `dims` world whose solid cells are `solid` (world order,
    /// `Config::index`, a bit a cell, low bit first) and whose highest solid row is `top`,
    /// into `out` (one byte a cell, plane order). `Ok(false)`: `cancel` was set and `out` is
    /// untouched. An error (a device that cannot hold the buffers, a failed submission) leaves
    /// `out` untouched too: the caller bakes on the CPU. A submission that outruns its wait marks
    /// the device faulted ([`Gpu::fault`]): nothing more is submitted to it, by this bake or
    /// any other.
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
        let max_words = limits.max_compute_workgroups_per_dimension.saturating_mul(WORKGROUP);
        let plan = plan_dispatches(dims, tables.wrap_z, top, tables.steps, tables.rays, self.cell_steps, max_words);
        ensure!(plan.iter().map(|p| u64::from(p.count)).sum::<u64>() == u64::from(words), "the dispatches cover the plane");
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
        // One record, rewritten before each submission: each is waited for before the next
        // is written, and a write lands before the submission that follows it.
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sky bake params"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let top = top.map_or(-1, |t| t as i32);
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
        // submissions and are not the frame path's (`Gpu::wait` counts those). A wait that
        // times out marks the device faulted, and one on a faulted device fails at once.
        let wait = |submission| gpu.wait_off_frame(Some(submission), SUBMIT_TIMEOUT).context("waiting for the sky bake");
        let mut last = None;
        for (k, dispatch) in plan.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(false);
            }
            gpu.check_alive().context("the sky bake's device")?;
            let vals: [u32; 8] = [w, h, d, top as u32, dispatch.first, dispatch.count, u32::from(tables.wrap_z), 0];
            gpu.queue.write_buffer(&params, 0, bytemuck::cast_slice(&vals));
            let mut encoder = gpu.encoder("sky bake");
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("sky bake"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &group, &[0]);
                pass.dispatch_workgroups(dispatch.count.div_ceil(WORKGROUP), 1, 1);
            }
            if k + 1 == plan.len() {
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

/// SKY-BAKE-BOUND: the dispatch planner, on the CPU (no adapter). The oracle is a step-for-step
/// replay of the kernel's loops (`shaders/sky_bake.wgsl`, `cell` and `escapes`) over a world with
/// nothing solid under `top`, where every ray runs as far as it can: a cell's steps there are the
/// most it can take on any terrain with that `top`.
#[cfg(test)]
mod plan_tests {
    use super::*;

    /// A fan of 17 rays of `len` steps each, climbing a row every `climb` steps and drifting in
    /// z by ray (some toward the front, some toward the back, some not at all).
    fn fan(len: u32, climb: i32) -> (Vec<[i32; 4]>, [[u32; 4]; 17]) {
        let mut steps = Vec::new();
        let mut rays = [[0u32; 4]; 17];
        for (r, ray) in rays.iter_mut().enumerate() {
            let first = steps.len() as u32;
            let drift = r as i32 % 3 - 1;
            for k in 0..len as i32 {
                steps.push([k / 2, 1 + k / climb, drift * k / 4, 0]);
            }
            *ray = [first, len, 0, 0];
        }
        (steps, rays)
    }

    /// The kernel's loop steps for plane cell `i` with nothing solid: 1, and with its foot
    /// under `top` every ray's steps up to the one that returns.
    fn kernel_steps(dims: (u32, u32, u32), top: Option<u32>, steps: &[[i32; 4]], rays: &[[u32; 4]; 17], i: u64) -> u64 {
        let (w, h, d) = (u64::from(dims.0), u64::from(dims.1), u64::from(dims.2));
        let y = (i / w) % h;
        let z = (i / (w * h)) as i64;
        let foot = y.max(1) as i64 - 1;
        let Some(top) = top.map(i64::from) else { return 1 };
        if foot >= top {
            return 1;
        }
        let mut n = 1;
        for &[first, len, _, _] in rays {
            for k in 0..len {
                n += 1;
                let o = steps[(first + k) as usize];
                let sy = foot + i64::from(o[1]);
                let sz = z + i64::from(o[2]);
                if sy >= h as i64 || sz < 0 || sz >= d as i64 || sy > top {
                    break;
                }
            }
        }
        n
    }

    fn word_steps(dims: (u32, u32, u32), top: Option<u32>, fan: &(Vec<[i32; 4]>, [[u32; 4]; 17]), word: u32) -> u64 {
        let n = u64::from(dims.0) * u64::from(dims.1) * u64::from(dims.2);
        (u64::from(word) * 4..(u64::from(word) * 4 + 4).min(n)).map(|i| kernel_steps(dims, top, &fan.0, &fan.1, i)).sum()
    }

    /// Every word in exactly one dispatch, in order, none over the budget (a lone word aside),
    /// none at most `max_words`, and each as long as it could be: the next word would have
    /// broken the budget or the cap.
    fn check(dims: (u32, u32, u32), top: Option<u32>, fan: &(Vec<[i32; 4]>, [[u32; 4]; 17]), budget: u64, max_words: u32) -> Vec<Dispatch> {
        let plan = plan_dispatches(dims, false, top, &fan.0, &fan.1, budget, max_words);
        let words = (u64::from(dims.0) * u64::from(dims.1) * u64::from(dims.2)).div_ceil(4) as u32;
        let mut next = 0;
        for (k, p) in plan.iter().enumerate() {
            assert_eq!(p.first, next, "{dims:?}: dispatch {k} starts at {} not {next}", p.first);
            assert!(p.count >= 1 && p.count <= max_words, "{dims:?}: dispatch {k} of {} words", p.count);
            let cost: u64 = (p.first..p.first + p.count).map(|j| word_steps(dims, top, fan, j)).sum();
            assert!(cost <= budget || p.count == 1, "{dims:?}: dispatch {k} costs {cost} > {budget}");
            let end = p.first + p.count;
            if end < words && p.count < max_words {
                assert!(cost + word_steps(dims, top, fan, end) > budget, "{dims:?}: dispatch {k} stops short");
            }
            next = end;
        }
        assert_eq!(next, words, "{dims:?}: the dispatches end at word {next} of {words}");
        plan
    }

    #[test]
    fn plan_bounds_short_and_long_fans() {
        let dims = (13, 24, 9);
        // A short fan: whole slabs to a dispatch; a long one: a few rows.
        let short = fan(3, 2);
        let long = fan(200, 7);
        let budget = 4000;
        let a = check(dims, Some(20), &short, budget, u32::MAX);
        let b = check(dims, Some(20), &long, budget, u32::MAX);
        assert!(b.len() > a.len(), "a long fan took no more dispatches ({} vs {})", b.len(), a.len());
        // The rows over `top` cost a step a cell, wherever the fan is long.
        let low = check(dims, Some(3), &long, budget, u32::MAX);
        assert!(low.len() < b.len(), "a low top took as many dispatches ({} vs {})", low.len(), b.len());
        check(dims, None, &long, budget, u32::MAX);
        check(dims, Some(0), &long, budget, u32::MAX);
    }

    #[test]
    fn plan_covers_seams_and_the_last_partial_word() {
        let long = fan(60, 3);
        // Widths that are no multiple of four: words straddle rows and slabs; 7·5·3 = 105 cells
        // leaves a last word of one cell.
        for dims in [(7, 5, 3), (5, 9, 4), (1, 3, 2), (6, 6, 6)] {
            for budget in [1, 50, 700, 5_000, u64::MAX] {
                for max_words in [1, 3, u32::MAX] {
                    check(dims, Some(dims.1 - 1), &long, budget, max_words);
                }
            }
        }
    }

    #[test]
    fn a_word_over_the_budget_is_a_dispatch_of_its_own() {
        let dims = (8, 16, 4);
        let long = fan(100, 5);
        let plan = check(dims, Some(15), &long, 10, u32::MAX);
        // Every word under `top` costs more than 10 on its own.
        assert!(plan.iter().filter(|p| p.count == 1).count() > 0);
    }
}

/// WRAP-RENDER: the bake's bound on a torus.
#[cfg(test)]
mod wrap_tests {
    use super::*;

    /// A hand-made fan: one ray straight up and one leaning toward -z.
    fn fan() -> (Vec<[i32; 4]>, [[u32; 4]; 17]) {
        let steps = vec![[0, 1, 0, 0], [0, 2, 0, 0], [0, 3, 0, 0], [0, 1, -1, 0], [0, 2, -2, 0], [0, 3, -3, 0]];
        let mut rays = [[0u32, 3, 0, 0]; 17];
        rays[1] = [3, 3, 0, 0];
        (steps, rays)
    }

    /// On a torus the leaning ray does not stop at the front row: the front cells cost more
    /// than a ring's, none less, and the plan still covers every word once.
    #[test]
    fn a_torus_row_costs_at_least_a_rings_and_the_front_row_more() {
        let dims = (8, 4, 4);
        let (steps, rays) = fan();
        let ring = row_costs(dims, false, Some(3), &steps, &rays);
        let torus = row_costs(dims, true, Some(3), &steps, &rays);
        assert!(ring.iter().zip(&torus).all(|(r, t)| t >= r));
        // Row z 0, y 1 (foot 0): the leaning ray's first sample is at z -1.
        assert!(torus[1] > ring[1], "torus {} ring {}", torus[1], ring[1]);
        let plan = plan_dispatches(dims, true, Some(3), &steps, &rays, 64, 1 << 20);
        let words = (8 * 4 * 4u32).div_ceil(4);
        let mut next = 0;
        for p in &plan {
            assert_eq!(p.first, next);
            next += p.count;
        }
        assert_eq!(next, words);
    }
}
