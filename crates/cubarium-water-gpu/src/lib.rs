//! **GPU-WATER-SPIKE** (2026-11-02, Wrysk: "yeah do 2"): fall and the virtual pipes as wgpu
//! compute, the substep loop resident on the GPU with one CPU↔GPU sync a tick — the first
//! piece of the scoping note's option D (`design/7_Research/gpu-water-scoping-2026-10-31.md`
//! §6, §7.2, §8.2). A spike: nothing in the game or the sim calls it; the bench
//! (`examples/gpu_water_spike.rs`) loads a world, steps it here and on the CPU rules, and times
//! it.
//!
//! What a tick is here: `substeps` × (fall, pipes), as the CPU's water leg runs them, minus
//! everything else in that loop (infiltration, the local exchange, the spring's share, sleep).
//! The rules are `cubarium_rules::water::column::fall` and `cubarium_rules::water::pipes`,
//! ported to WGSL (`src/shaders/`); [`PipeParams`] is the CPU's own knob struct.
//!
//! **Fixed point** ([`ONE`]): free water is a u32 count of 2^30 units to the cell. Every
//! transfer is an integer debited and credited identically, so the water is conserved exactly
//! (the only term besides the cells is what a column full to the ceiling could not take,
//! [`Tick::unplaced`], which the CPU spills). Volumes over a cell are u64, so the device needs
//! `SHADER_INT64`.
//!
//! **The one sync**: each tick ends with a compaction of every cell the tick wrote into a list
//! of (cell, fill) pairs, copied back and scattered into the caller's mirror. The step count of
//! each substep's pipes is planned on the GPU from atomic maxima, and the steps past it are
//! dispatched with zero workgroups, so nothing is read back between substeps.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium_rules::water::Grid;
use cubarium_rules::water::pipes::PipeParams;
use wgpu::util::DeviceExt;

/// Units of free water in a full cell.
pub const ONE: u32 = 1 << 30;

/// Rows per mask word on the GPU.
pub const MASK_ROWS: usize = 32;

/// A fill, as a fraction of the cell, in units: rounded, and clamped to `0..=1`.
pub fn to_units(f: f64) -> u32 {
    if f.is_nan() || f <= 0.0 {
        return 0;
    }
    (f.min(1.0) * f64::from(ONE)).round() as u32
}

/// Units as a fraction of the cell.
pub fn from_units(u: u32) -> f64 {
    f64::from(u) / f64::from(ONE)
}

/// The water's static geometry: per column, its solid rows as `words` u32 masks and its
/// sky-open floor and floor material ([`Terrain::sky`], [`Terrain::soil_floor`]).
#[derive(Clone, Debug)]
pub struct Terrain {
    pub grid: Grid,
    pub words: usize,
    pub solid: Vec<u32>,
    /// Per column: the sky floor in bits 0..16 (`height`: no sky-open run) and bit 16 set
    /// when the floor rests on soil.
    pub colinfo: Vec<u32>,
}

impl Terrain {
    /// From each cell's solidity and whether it is soil, by index (`y * plane + col`).
    pub fn new(grid: Grid, solid: impl Fn(usize) -> bool, soil: impl Fn(usize) -> bool) -> Terrain {
        let (plane, height) = (grid.plane(), grid.height);
        assert!(height < 1 << 16, "the sky floor packs into 16 bits");
        let words = height.div_ceil(MASK_ROWS);
        let mut masks = vec![0u32; plane * words];
        let mut colinfo = vec![0u32; plane];
        for col in 0..plane {
            for y in 0..height {
                if solid(y * plane + col) {
                    masks[col * words + y / MASK_ROWS] |= 1 << (y % MASK_ROWS);
                }
            }
            // The sky-open run: the void run whose top is the world's top row (`ensure_void_runs`).
            let mut b = height;
            while b > 0 && !solid((b - 1) * plane + col) {
                b -= 1;
            }
            let soil_floor = b < height && b > 0 && soil((b - 1) * plane + col);
            colinfo[col] = b as u32 | (u32::from(soil_floor) << 16);
        }
        Terrain {
            grid,
            words,
            solid: masks,
            colinfo,
        }
    }

    pub fn sky(&self, col: usize) -> usize {
        (self.colinfo[col] & 0xffff) as usize
    }

    pub fn soil_floor(&self, col: usize) -> bool {
        self.colinfo[col] >> 16 & 1 != 0
    }

    pub fn is_solid(&self, col: usize, y: usize) -> bool {
        self.solid[col * self.words + y / MASK_ROWS] >> (y % MASK_ROWS) & 1 != 0
    }
}

/// A headless, compute-only wgpu device for the spike: Vulkan, the adapter `CUBARIUM_GPU` names
/// (a substring of its name) or the high-performance one, with `SHADER_INT64` and the
/// adapter's timestamp features and buffer sizes.
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    pub driver: String,
    /// Timestamps at pass boundaries.
    pub timestamps: bool,
    errors: Arc<Mutex<Vec<String>>>,
}

impl Gpu {
    /// `indirect_validation`: wgpu's own check of every indirect dispatch's arguments (an extra
    /// dispatch each). The spike's arguments are written by its own `plan`, never past the
    /// dense workgroup count, so the bench turns it off by default and can measure it on.
    pub fn open(indirect_validation: bool) -> Result<Gpu> {
        pollster::block_on(Self::open_async(indirect_validation))
    }

    async fn open_async(indirect_validation: bool) -> Result<Gpu> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        desc.backends = wgpu::Backends::VULKAN;
        if indirect_validation {
            desc.flags.insert(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        } else {
            desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        }
        let instance = wgpu::Instance::new(desc);
        let wanted = std::env::var("CUBARIUM_GPU").ok().filter(|n| !n.is_empty()).map(|n| n.to_lowercase());
        let mut adapter = None;
        if let Some(name) = &wanted {
            adapter = instance
                .enumerate_adapters(wgpu::Backends::VULKAN)
                .await
                .into_iter()
                .find(|a| a.get_info().name.to_lowercase().contains(name));
        }
        let adapter = match adapter {
            Some(a) => a,
            None => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .context("request a Vulkan adapter")?,
        };
        let info = adapter.get_info();
        ensure!(
            adapter.features().contains(wgpu::Features::SHADER_INT64),
            "{} lacks SHADER_INT64 (the spike's u64 volumes)",
            info.name
        );
        let stamps = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let features = wgpu::Features::SHADER_INT64 | (adapter.features() & stamps);
        let limits = adapter.limits();
        let required_limits = wgpu::Limits {
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_storage_buffers_per_shader_stage: 16.min(limits.max_storage_buffers_per_shader_stage),
            ..wgpu::Limits::default()
        };
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("gpu-water-spike"),
                required_features: features,
                required_limits,
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            })
            .await
            .context("request the spike's device")?;
        let errors = Arc::new(Mutex::new(Vec::new()));
        let sink = errors.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            eprintln!("gpu-water-spike: wgpu error: {e}");
            let mut v = sink.lock().unwrap_or_else(|p| p.into_inner());
            if v.len() < 32 {
                v.push(e.to_string());
            }
        }));
        Ok(Gpu {
            timestamps: features.contains(stamps),
            name: info.name.clone(),
            driver: format!("{} {}", info.driver, info.driver_info),
            device,
            queue,
            errors,
        })
    }

    /// Fails with the device's first error since the last check, if any.
    pub fn check(&self) -> Result<()> {
        let mut v = self.errors.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(e) = v.first().cloned() {
            v.clear();
            bail!("wgpu: {e}");
        }
        Ok(())
    }

    fn wait(&self, sub: wgpu::SubmissionIndex) -> Result<()> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(sub),
                timeout: Some(Duration::from_secs(60)),
            })
            .map_err(|e| anyhow::anyhow!("poll: {e:?}"))?;
        Ok(())
    }
}

/// The WGSL, as one module.
pub fn shader_source() -> String {
    [
        include_str!("shaders/common.wgsl"),
        include_str!("shaders/fall.wgsl"),
        include_str!("shaders/pipes.wgsl"),
        include_str!("shaders/readback.wgsl"),
    ]
    .join("\n")
}

/// How the bench runs the step.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Faces, limiter and apply over a gathered list of the columns that can move water,
    /// rather than every column.
    pub list: bool,
    /// One compute pass a dispatch with timestamps on each (per-kernel times); otherwise one
    /// pass a tick with a timestamp at each end.
    pub profile: bool,
    /// Pipe steps recorded per substep, at most `max_steps`: a plan wanting more counts an
    /// overflow ([`Tick::overflow`]) and runs short.
    pub recorded: u32,
    /// Capacity of the delta list, entries.
    pub cap: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kernel {
    TickBegin,
    Fall,
    ScanFirst,
    Scan,
    Plan,
    Gather,
    Args,
    Faces,
    Limit,
    Apply,
    Compact,
}

impl Kernel {
    const ALL: [Kernel; 11] = [
        Kernel::TickBegin,
        Kernel::Fall,
        Kernel::ScanFirst,
        Kernel::Scan,
        Kernel::Plan,
        Kernel::Gather,
        Kernel::Args,
        Kernel::Faces,
        Kernel::Limit,
        Kernel::Apply,
        Kernel::Compact,
    ];

    fn entry(self) -> &'static str {
        match self {
            Kernel::TickBegin => "tick_begin",
            Kernel::Fall => "fall",
            Kernel::ScanFirst => "scan_first",
            Kernel::Scan => "scan",
            Kernel::Plan => "plan",
            Kernel::Gather => "gather",
            Kernel::Args => "args",
            Kernel::Faces => "faces",
            Kernel::Limit => "limit",
            Kernel::Apply => "apply",
            Kernel::Compact => "compact",
        }
    }

    /// Writes the indirect arguments (group 1).
    fn writes_args(self) -> bool {
        matches!(self, Kernel::Plan | Kernel::Args)
    }
}

#[derive(Clone, Copy, Debug)]
enum How {
    Direct(u32),
    /// Byte offset into the indirect buffer.
    Indirect(u64),
}

/// What one tick did and cost.
#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// GPU time from the first pass's start to the last pass's end, ms (timestamps).
    pub gpu_ms: f64,
    /// The copies back (glob and the delta list), ms (timestamps; 0 without encoder stamps).
    pub copy_ms: f64,
    /// Wall time from submit to the mapped readback, ms.
    pub wait_ms: f64,
    /// Wall time to scatter the deltas into the mirror, ms.
    pub scatter_ms: f64,
    /// Wall time of the whole call, ms.
    pub wall_ms: f64,
    /// Cells written this tick (delta entries).
    pub deltas: u32,
    /// Readback bytes copied over the bus.
    pub bytes: u64,
    /// Extra syncs this tick (the delta list outgrew the copy estimate).
    pub resyncs: u32,
    /// The delta list overflowed its capacity: the mirror was refreshed whole.
    pub full_refresh: bool,
    /// Pipe steps run over the tick's substeps.
    pub steps: u32,
    /// Substeps whose plan wanted more steps than were recorded.
    pub overflow: u32,
    /// Units a column full to the ceiling could not take (the CPU spills them).
    pub unplaced: u64,
    /// Units a take could not find: never expected (a conservation break).
    pub short: u64,
    /// Listed column-steps (list mode).
    pub listed: u32,
    /// Dispatches recorded, and how many of them had workgroups (the rest are the steps past
    /// the plan's count).
    pub dispatches: u32,
    pub live_dispatches: u32,
    /// Per kernel, ms (profile mode), in [`GpuWater::kernel_names`] order.
    pub kernels: Vec<f64>,
}

/// The GPU water state and its kernels.
pub struct GpuWater {
    device: wgpu::Device,
    queue: wgpu::Queue,
    timestamps: bool,
    plane: usize,
    cells: usize,
    opts: Options,
    substeps: u32,
    free: wgpu::Buffer,
    q: wgpu::Buffer,
    glob: wgpu::Buffer,
    deltas: wgpu::Buffer,
    staging: wgpu::Buffer,
    bg0: wgpu::BindGroup,
    bg1: wgpu::BindGroup,
    indirect: wgpu::Buffer,
    pipelines: Vec<(Kernel, wgpu::ComputePipeline)>,
    steps: Vec<(Kernel, How)>,
    queries: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
    /// Entries the next tick copies back (grown from the last tick's count).
    estimate: u32,
}

const GLOB_BYTES: u64 = 64;
const G_SPEED: usize = 1;
const G_DELTAS: usize = 4;
const G_UNPLACED: usize = 5;
const G_STEPS_TOTAL: usize = 7;
const G_OVERFLOW: usize = 8;
const G_SHORT: usize = 11;
const G_LISTED: usize = 13;

impl GpuWater {
    /// Upload `fills` (units, one per cell) and the faces' discharges `q` (per column, `+x` and
    /// `+z`, m²/s), with the pipes' `params`, their hydraulic substep `dt` seconds, `substeps` a
    /// tick and the last call's fastest face `speed`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        terrain: &Terrain,
        fills: &[u32],
        q: &[[f32; 2]],
        params: &PipeParams,
        dt: f64,
        substeps: u32,
        speed: f32,
        opts: Options,
    ) -> Result<GpuWater> {
        let grid = terrain.grid;
        let (plane, height, words) = (grid.plane(), grid.height, terrain.words);
        let cells = grid.cells();
        ensure!(fills.len() == cells && q.len() == plane, "state sizes");
        ensure!(opts.recorded >= 1 && opts.recorded <= params.max_steps.max(1), "recorded steps 1..=max_steps");
        let device = gpu.device.clone();
        let groups = plane.div_ceil(64) as u32;
        let to_unit = |cells: f64| (cells.max(0.0) * f64::from(ONE)).round() as u32;
        let f = |v: f64| (v as f32).to_bits();
        let params_words: [u32; 28] = [
            plane as u32,
            grid.width as u32,
            grid.depth as u32,
            height as u32,
            u32::from(grid.wrap_z),
            words as u32,
            groups,
            opts.cap,
            f(dt),
            f(params.voxel_m),
            f(params.cfl),
            f(params.theta),
            f(params.manning[0]),
            f(params.manning[1]),
            f(params.retain[0]),
            f(params.retain[1]),
            to_unit(params.retain[0]),
            to_unit(params.retain[1]),
            f(params.froude_max),
            f(params.damping),
            f(params.damping_depth),
            f(params.deadband),
            f(params.hold),
            f(params.q_stop),
            params.max_steps.max(1),
            opts.recorded,
            u32::from(opts.list),
            0,
        ];
        let mut wet = vec![0u32; plane * words];
        for (i, &u) in fills.iter().enumerate() {
            if u > 0 {
                let (y, col) = (i / plane, i % plane);
                wet[col * words + y / MASK_ROWS] |= 1 << (y % MASK_ROWS);
            }
        }
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let init = |label: &str, bytes: &[u8], usage: wgpu::BufferUsages| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage,
            })
        };
        let zeroed = |label: &str, size: u64, usage: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(16),
                usage,
                mapped_at_creation: false,
            })
        };
        let uniform = init("params", bytemuck::cast_slice(&params_words), wgpu::BufferUsages::UNIFORM);
        let free = init("free", bytemuck::cast_slice(fills), storage);
        let wetb = init("wet", bytemuck::cast_slice(&wet), storage);
        let solid = init("solid", bytemuck::cast_slice(&terrain.solid), wgpu::BufferUsages::STORAGE);
        let colinfo = init("colinfo", bytemuck::cast_slice(&terrain.colinfo), wgpu::BufferUsages::STORAGE);
        let qflat: Vec<f32> = q.iter().flatten().copied().collect();
        let qb = init("q", bytemuck::cast_slice(&qflat), storage);
        let nq = zeroed("nq", plane as u64 * 8, storage);
        let stk = zeroed("stk", plane as u64 * 8, storage);
        let lam = zeroed("lam", plane as u64 * 4, storage);
        let outv = zeroed("outv", plane as u64 * 32, storage);
        let changed = zeroed("changed", (plane * words) as u64 * 4, storage);
        let mut g = [0u32; 16];
        g[G_SPEED] = speed.to_bits();
        let glob = init("glob", bytemuck::cast_slice(&g), storage);
        let deltas = zeroed("deltas", u64::from(opts.cap) * 8, storage);
        let list = zeroed("list", plane as u64 * 4, storage);
        let slots = 2 * opts.recorded as usize;
        let mut ind = vec![0u32; slots * 3];
        for s in 0..slots {
            ind[s * 3 + 1] = 1;
            ind[s * 3 + 2] = 1;
        }
        let indirect = init(
            "indirect",
            bytemuck::cast_slice(&ind),
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
        );
        let staging = zeroed(
            "staging",
            GLOB_BYTES + u64::from(opts.cap) * 8,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );

        let entry = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let rw = wgpu::BufferBindingType::Storage { read_only: false };
        let ro = wgpu::BufferBindingType::Storage { read_only: true };
        let tys = [
            wgpu::BufferBindingType::Uniform,
            rw,
            rw,
            ro,
            ro,
            rw,
            rw,
            rw,
            rw,
            rw,
            rw,
            rw,
            rw,
            rw,
        ];
        let entries0: Vec<_> = tys.iter().enumerate().map(|(i, &t)| entry(i as u32, t)).collect();
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water"),
            entries: &entries0,
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water args"),
            entries: &[entry(0, rw)],
        });
        let bufs = [
            &uniform, &free, &wetb, &solid, &colinfo, &qb, &nq, &stk, &lam, &outv, &changed, &glob, &deltas, &list,
        ];
        let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water"),
            layout: &bgl0,
            entries: &bufs
                .iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect::<Vec<_>>(),
        });
        let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water args"),
            layout: &bgl1,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: indirect.as_entire_binding(),
            }],
        });
        let layout0 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water"),
            bind_group_layouts: &[Some(&bgl0)],
            immediate_size: 0,
        });
        let layout1 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water args"),
            bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let pipelines = Kernel::ALL
            .iter()
            .map(|&k| {
                let p = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(k.entry()),
                    layout: Some(if k.writes_args() { &layout1 } else { &layout0 }),
                    module: &module,
                    entry_point: Some(k.entry()),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (k, p)
            })
            .collect();
        gpu.check().context("building the water kernels")?;

        // The tick's dispatches, the same every tick.
        let mut steps = vec![(Kernel::TickBegin, How::Direct(1))];
        let rec = opts.recorded as u64;
        for _ in 0..substeps {
            steps.push((Kernel::Fall, How::Direct(groups)));
            steps.push((Kernel::ScanFirst, How::Direct(groups)));
            steps.push((Kernel::Plan, How::Direct(1)));
            for k in 0..rec {
                let every = if k == 0 { How::Direct(groups) } else { How::Indirect(k * 12) };
                if k > 0 {
                    steps.push((Kernel::Scan, every));
                }
                let lap = if opts.list {
                    steps.push((Kernel::Gather, every));
                    steps.push((Kernel::Args, How::Direct(1)));
                    How::Indirect((rec + k) * 12)
                } else {
                    every
                };
                steps.push((Kernel::Faces, lap));
                steps.push((Kernel::Limit, lap));
                steps.push((Kernel::Apply, lap));
            }
        }
        steps.push((Kernel::Compact, How::Direct(groups)));

        let queries = gpu.timestamps.then(|| {
            let n = (steps.len() as u32 * 2 + 4).min(4096);
            let qs = device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("water stamps"),
                ty: wgpu::QueryType::Timestamp,
                count: n,
            });
            let resolve = zeroed(
                "stamps resolve",
                u64::from(n) * 8,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            );
            let read = zeroed(
                "stamps read",
                u64::from(n) * 8,
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            );
            (qs, resolve, read)
        });
        ensure!(
            !opts.profile || steps.len() * 2 + 4 <= 4096,
            "profile mode needs {} timestamps",
            steps.len() * 2 + 4
        );
        Ok(GpuWater {
            device,
            queue: gpu.queue.clone(),
            timestamps: gpu.timestamps,
            plane,
            cells,
            opts,
            substeps,
            free,
            q: qb,
            glob,
            deltas,
            staging,
            bg0,
            bg1,
            indirect,
            pipelines,
            steps,
            queries,
            estimate: 1 << 16,
        })
    }

    /// The kernels' names, in [`Tick::kernels`] order.
    pub fn kernel_names() -> Vec<&'static str> {
        Kernel::ALL.iter().map(|k| k.entry()).collect()
    }

    fn pipeline(&self, k: Kernel) -> &wgpu::ComputePipeline {
        &self.pipelines.iter().find(|(p, _)| *p == k).expect("every kernel has a pipeline").1
    }

    fn dispatch(&self, pass: &mut wgpu::ComputePass<'_>, k: Kernel, how: How) {
        pass.set_pipeline(self.pipeline(k));
        pass.set_bind_group(0, &self.bg0, &[]);
        if k.writes_args() {
            pass.set_bind_group(1, &self.bg1, &[]);
        }
        match how {
            How::Direct(n) => pass.dispatch_workgroups(n, 1, 1),
            How::Indirect(off) => pass.dispatch_workgroups_indirect(&self.indirect, off),
        }
        if k.writes_args() {
            // The indirect buffer leaves the pass's bindings before any dispatch reads it as
            // arguments.
            pass.set_bind_group(1, None::<&wgpu::BindGroup>, &[]);
        }
    }

    /// One tick: `substeps` × (fall, pipes), then the one readback. With `mirror` (one fill a
    /// cell, units), every cell the tick wrote is scattered into it.
    pub fn tick(&mut self, gpu: &Gpu, mirror: Option<&mut [u32]>) -> Result<Tick> {
        let start = Instant::now();
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water tick") });
        let stamps = self.queries.as_ref().filter(|_| self.timestamps);
        let mut q_used = 0u32;
        if let Some((qs, ..)) = stamps.filter(|_| self.opts.profile) {
            for (j, &(k, how)) in self.steps.iter().enumerate() {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(k.entry()),
                    timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                        query_set: qs,
                        beginning_of_pass_write_index: Some(2 * j as u32),
                        end_of_pass_write_index: Some(2 * j as u32 + 1),
                    }),
                });
                self.dispatch(&mut pass, k, how);
            }
            q_used = 2 * self.steps.len() as u32;
        } else {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water tick"),
                timestamp_writes: stamps.map(|(qs, ..)| wgpu::ComputePassTimestampWrites {
                    query_set: qs,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
            });
            for &(k, how) in &self.steps {
                self.dispatch(&mut pass, k, how);
            }
            drop(pass);
            if stamps.is_some() {
                q_used = 2;
            }
        }
        let est = self.estimate.min(self.opts.cap);
        if let Some((qs, ..)) = stamps {
            enc.write_timestamp(qs, q_used);
        }
        enc.copy_buffer_to_buffer(&self.glob, 0, &self.staging, 0, GLOB_BYTES);
        enc.copy_buffer_to_buffer(&self.deltas, 0, &self.staging, GLOB_BYTES, u64::from(est) * 8);
        if let Some((qs, resolve, read)) = stamps {
            enc.write_timestamp(qs, q_used + 1);
            let n = q_used + 2;
            enc.resolve_query_set(qs, 0..n, resolve, 0);
            enc.copy_buffer_to_buffer(resolve, 0, read, 0, u64::from(n) * 8);
        }
        let submitted = Instant::now();
        let sub = self.queue.submit([enc.finish()]);
        let span = GLOB_BYTES + u64::from(est) * 8;
        self.staging.slice(..span).map_async(wgpu::MapMode::Read, |_| {});
        if let Some((_, _, read)) = stamps {
            read.slice(..u64::from(q_used + 2) * 8).map_async(wgpu::MapMode::Read, |_| {});
        }
        gpu.wait(sub)?;
        gpu.check()?;
        let mut t = Tick {
            wait_ms: submitted.elapsed().as_secs_f64() * 1e3,
            dispatches: self.steps.len() as u32,
            bytes: span,
            ..Tick::default()
        };
        let g: [u32; 16] = {
            let view = self.staging.slice(..GLOB_BYTES).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
            let mut g = [0u32; 16];
            g.copy_from_slice(bytemuck::cast_slice(&view));
            g
        };
        t.deltas = g[G_DELTAS];
        t.steps = g[G_STEPS_TOTAL];
        t.overflow = g[G_OVERFLOW];
        t.unplaced = u64::from(g[G_UNPLACED]) | (u64::from(g[G_UNPLACED + 1]) << 32);
        t.short = u64::from(g[G_SHORT]) | (u64::from(g[G_SHORT + 1]) << 32);
        t.listed = g[G_LISTED];
        let empty_steps = self.substeps * self.opts.recorded - t.steps.min(self.substeps * self.opts.recorded);
        // A step past the count: scan, faces, limit, apply (and gather in list mode) run empty.
        let per_step = if self.opts.list { 5 } else { 4 };
        t.live_dispatches = t.dispatches - empty_steps * per_step;
        let n = t.deltas;
        let scatter = |m: &mut [u32], bytes: &[u8]| {
            for e in bytemuck::cast_slice::<u8, [u32; 2]>(bytes) {
                m[e[0] as usize] = e[1];
            }
        };
        let mut mirror = mirror;
        let got = n.min(est);
        let t_scatter = Instant::now();
        if let Some(m) = mirror.as_mut().filter(|_| got > 0) {
            let view = self.staging.slice(GLOB_BYTES..GLOB_BYTES + u64::from(got) * 8).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
            scatter(m, &view);
        }
        t.scatter_ms = t_scatter.elapsed().as_secs_f64() * 1e3;
        self.staging.unmap();
        if let Some((_, _, read)) = stamps {
            {
                let view = read.slice(..u64::from(q_used + 2) * 8).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
                let ts: &[u64] = bytemuck::cast_slice(&view);
                let period = f64::from(self.queue.get_timestamp_period()) / 1e6;
                let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * period;
                t.gpu_ms = ms(ts[0], ts[q_used as usize - 1]);
                t.copy_ms = ms(ts[q_used as usize], ts[q_used as usize + 1]);
                if self.opts.profile {
                    let mut per = vec![0.0; Kernel::ALL.len()];
                    for (j, &(k, _)) in self.steps.iter().enumerate() {
                        let at = Kernel::ALL.iter().position(|&x| x == k).expect("kernel");
                        per[at] += ms(ts[2 * j], ts[2 * j + 1]);
                    }
                    t.kernels = per;
                }
            }
            read.unmap();
        }
        if n > est {
            if n <= self.opts.cap {
                // The list outgrew the estimate: the rest, in a second sync.
                let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water deltas") });
                let (from, len) = (u64::from(est) * 8, u64::from(n - est) * 8);
                enc.copy_buffer_to_buffer(&self.deltas, from, &self.staging, GLOB_BYTES, len);
                let sub = self.queue.submit([enc.finish()]);
                self.staging.slice(GLOB_BYTES..GLOB_BYTES + len).map_async(wgpu::MapMode::Read, |_| {});
                gpu.wait(sub)?;
                if let Some(m) = mirror.as_mut() {
                    let view = self.staging.slice(GLOB_BYTES..GLOB_BYTES + len).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
                    scatter(m, &view);
                }
                self.staging.unmap();
                t.resyncs = 1;
                t.bytes += len;
            } else {
                t.full_refresh = true;
                if let Some(m) = mirror.as_mut() {
                    m.copy_from_slice(&self.read_free(gpu)?);
                }
                t.bytes += self.cells as u64 * 4;
            }
        }
        self.estimate = (n + n / 4 + 4096).clamp(1 << 16, self.opts.cap);
        t.wall_ms = start.elapsed().as_secs_f64() * 1e3;
        Ok(t)
    }

    fn read_buffer(&self, gpu: &Gpu, src: &wgpu::Buffer, bytes: u64) -> Result<Vec<u8>> {
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read back"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("read back") });
        enc.copy_buffer_to_buffer(src, 0, &read, 0, bytes);
        let sub = self.queue.submit([enc.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(sub)?;
        gpu.check()?;
        let out = read.slice(..).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?.to_vec();
        read.unmap();
        Ok(out)
    }

    /// The whole free-water state, units (the save's read: one 4-byte word a cell).
    pub fn read_free(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let bytes = self.read_buffer(gpu, &self.free, self.cells as u64 * 4)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }

    /// The faces' discharges, m²/s, per column (`+x`, `+z`).
    pub fn read_q(&self, gpu: &Gpu) -> Result<Vec<[f32; 2]>> {
        let bytes = self.read_buffer(gpu, &self.q, self.plane as u64 * 8)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }
}
