//! **GPU-WATER-D** (2026-11-02, Wrysk: "yes do it"): the water's substep loop as wgpu compute,
//! resident on the GPU with one CPU↔GPU sync a tick — option D of
//! `design/7_Research/gpu-water-scoping-2026-10-31.md` (§6, §10), grown from GPU-WATER-SPIKE's
//! fall and pipes.
//!
//! A tick here is the CPU's water leg minus its slow tail: the CPU's writes since the last
//! readback applied first; the sky's rain (reserved by the CPU's weather, spread here) and
//! evaporation; then `substeps` × (infiltration, fall, the spring's share, the virtual pipes,
//! the local exchange). Soil drainage, the water table, the outlet and the lake drain stay on
//! the CPU, against the world's own water, which the readback keeps whole (the **mirror**). The
//! rules are `cubarium_rules::water` and `cubarium_voxel::water`'s, ported to WGSL
//! (`src/shaders/`); sleep is dropped (a GPU runs every column for less than the bookkeeping).
//!
//! **Fixed point** ([`ONE`]): free water is a u32 count of 2^30 units to the cell. Every
//! transfer is an integer debited and credited identically, so the water is conserved exactly;
//! what leaves or enters is counted (rain, evaporation, infiltration, the springs, what a full
//! column could not take) and booked by the CPU. Volumes over a cell are 64-bit, written in the
//! WGSL as u32 halves with the carries by hand (`int64.wgsl`, WATER-U32: no native u64, which two
//! NVIDIA drivers miscompiled), so the device needs no `SHADER_INT64`.
//!
//! **The one sync**: each tick ends with a compaction of every cell the tick wrote into a list
//! of (cell, fill) pairs, copied back with the tick's totals and scattered into the caller's
//! mirror. Nothing is read back between substeps: the pipes' step counts are planned on the
//! GPU, and the rain's rounds plan their shares there too.
//!
//! [`leg::GpuLeg`] drives a `cubarium_voxel::World` with it; [`GpuWater`] is the device state
//! and its kernels, usable on its own (the tests and the bench).

#![forbid(unsafe_code)]

pub mod guard;
pub mod leg;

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

/// The most substeps a tick (the spring region's layout).
pub const MAX_SUBSTEPS: u32 = 16;

/// Storage buffers one pipeline binds at most (11 in group 0, the args buffer in group 1):
/// what a device must allow per shader stage.
pub const STORAGE_BUFFERS: u32 = 12;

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

/// The water's static geometry: per column, its solid rows and its soil rows as `words` u32
/// masks, and its sky-open floor and floor material ([`Terrain::sky`], [`Terrain::soil_floor`]).
#[derive(Clone, Debug)]
pub struct Terrain {
    pub grid: Grid,
    pub words: usize,
    pub solid: Vec<u32>,
    pub soil: Vec<u32>,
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
        let mut soils = vec![0u32; plane * words];
        let mut sky = vec![height as u32; plane];
        for col in 0..plane {
            for y in 0..height {
                let i = y * plane + col;
                if solid(i) {
                    masks[col * words + y / MASK_ROWS] |= 1 << (y % MASK_ROWS);
                }
                if soil(i) {
                    soils[col * words + y / MASK_ROWS] |= 1 << (y % MASK_ROWS);
                }
            }
            // The sky-open run: the void run whose top is the world's top row (`ensure_void_runs`).
            let mut b = height;
            while b > 0 && !solid((b - 1) * plane + col) {
                b -= 1;
            }
            sky[col] = b as u32;
        }
        Terrain::assemble(grid, masks, soils, &sky)
    }

    /// From the world's own masks (`cubarium_voxel::water::gpu::Geometry`): non-solid and soil
    /// rows as `u128` words (`grid.mask_words()` a column), and each column's sky-open floor.
    pub fn from_masks(grid: Grid, void: &[u128], soil: &[u128], sky: &[u32]) -> Terrain {
        let (plane, height) = (grid.plane(), grid.height);
        assert!(height < 1 << 16, "the sky floor packs into 16 bits");
        let words = height.div_ceil(MASK_ROWS);
        let w128 = grid.mask_words();
        let mut solid = vec![0u32; plane * words];
        let mut soils = vec![0u32; plane * words];
        for col in 0..plane {
            for k in 0..words {
                let (q, sh) = (k * MASK_ROWS / 128, (k * MASK_ROWS) % 128);
                let v = (void[col * w128 + q] >> sh) as u32;
                let rows = (height - k * MASK_ROWS).min(MASK_ROWS);
                let valid = if rows == 32 { u32::MAX } else { (1u32 << rows) - 1 };
                solid[col * words + k] = !v & valid;
                if !soil.is_empty() {
                    soils[col * words + k] = (soil[col * w128 + q] >> sh) as u32 & valid;
                }
            }
        }
        Terrain::assemble(grid, solid, soils, sky)
    }

    fn assemble(grid: Grid, solid: Vec<u32>, soil: Vec<u32>, sky: &[u32]) -> Terrain {
        let (plane, height) = (grid.plane(), grid.height);
        let words = height.div_ceil(MASK_ROWS);
        let mut t = Terrain {
            grid,
            words,
            solid,
            soil,
            colinfo: vec![0; plane],
        };
        for col in 0..plane {
            let b = (sky[col] as usize).min(height);
            let soil_floor = b < height && b > 0 && t.soil_row(col, b - 1);
            t.colinfo[col] = b as u32 | (u32::from(soil_floor) << 16);
        }
        t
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

    pub fn soil_row(&self, col: usize, y: usize) -> bool {
        self.soil[col * self.words + y / MASK_ROWS] >> (y % MASK_ROWS) & 1 != 0
    }
}

/// A headless, compute-only wgpu device: Vulkan, the adapter `CUBARIUM_GPU` names (a substring
/// of its name) or the high-performance one, with [`STORAGE_BUFFERS`] storage buffers a stage,
/// the adapter's buffer sizes and its timestamp features.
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
    /// dispatch each). The step plan writes them itself, never past the dense workgroup count,
    /// so it is off by default.
    pub fn open(indirect_validation: bool) -> Result<Gpu> {
        pollster::block_on(Self::open_async(indirect_validation))
    }

    async fn open_async(indirect_validation: bool) -> Result<Gpu> {
        // The kill switch (`CUBARIUM_WATER_GPU=off`), the agent guard and the test opt-in
        // ([`guard`]): refused, nothing is opened and the CPU steps the water.
        if let Some(why) = guard::refusal() {
            bail!(why);
        }
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        desc.backends = wgpu::Backends::VULKAN;
        if indirect_validation {
            desc.flags.insert(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        } else {
            desc.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        }
        let instance = wgpu::Instance::new(desc);
        let wanted = std::env::var("CUBARIUM_GPU").ok().filter(|n| !n.is_empty()).map(|n| n.to_lowercase());
        let adapter = if let Some(name) = &wanted {
            instance
                .enumerate_adapters(wgpu::Backends::VULKAN)
                .await
                .into_iter()
                .find(|a| a.get_info().name.to_lowercase().contains(name))
                .with_context(|| format!("no Vulkan adapter matches CUBARIUM_GPU={name}"))?
        } else {
            instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .context("request a Vulkan adapter")?
        };
        let info = adapter.get_info();
        ensure!(info.device_type != wgpu::DeviceType::Cpu, "{} is a software adapter", info.name);
        let limits = adapter.limits();
        ensure!(
            limits.max_storage_buffers_per_shader_stage >= STORAGE_BUFFERS,
            "{} allows {} storage buffers a stage, the water binds {STORAGE_BUFFERS}",
            info.name,
            limits.max_storage_buffers_per_shader_stage
        );
        let stamps = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let features = adapter.features() & (stamps | wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
        let required_limits = wgpu::Limits {
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_storage_buffers_per_shader_stage: STORAGE_BUFFERS,
            ..wgpu::Limits::default()
        };
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("gpu-water"),
                required_features: features,
                required_limits,
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            })
            .await
            .context("request the water's device")?;
        let errors = Arc::new(Mutex::new(Vec::new()));
        let sink = errors.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            eprintln!("gpu-water: wgpu error: {e}");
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

/// The 64-bit helpers on u32 halves (`W64`) every kernel's 64-bit quantity goes through
/// (WATER-U32), on their own: `tests/it/gpu_int64.rs` holds them against the CPU on the device.
pub fn int64_source() -> &'static str {
    include_str!("shaders/int64.wgsl")
}

/// The WGSL, as one module.
pub fn shader_source() -> String {
    [
        include_str!("shaders/int64.wgsl"),
        include_str!("shaders/common.wgsl"),
        include_str!("shaders/surface.wgsl"),
        include_str!("shaders/fall.wgsl"),
        include_str!("shaders/pipes.wgsl"),
        include_str!("shaders/local.wgsl"),
        include_str!("shaders/readback.wgsl"),
    ]
    .join("\n")
}

/// Which parts of the tick run: all of them for the backend; one at a time for the tests that
/// hold each kernel against its CPU rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phases {
    pub writes: bool,
    pub sky: bool,
    pub infiltrate: bool,
    pub fall: bool,
    pub spring: bool,
    pub pipes: bool,
    pub local: bool,
}

impl Phases {
    pub const ALL: Phases = Phases {
        writes: true,
        sky: true,
        infiltrate: true,
        fall: true,
        spring: true,
        pipes: true,
        local: true,
    };
    pub const NONE: Phases = Phases {
        writes: true,
        sky: false,
        infiltrate: false,
        fall: false,
        spring: false,
        pipes: false,
        local: false,
    };
}

/// How the state is laid out and the tick recorded.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// One compute pass a dispatch with timestamps on each (per-kernel times); otherwise one
    /// pass a tick with a timestamp at each end.
    pub profile: bool,
    /// Pipe steps recorded per substep, at most `max_steps`: a plan wanting more counts an
    /// overflow ([`Tick::overflow`]) and runs short.
    pub recorded: u32,
    /// Capacity of the delta list, entries (past it, the mirror is refreshed whole).
    pub cap: u32,
    /// The local rule's slots a substep: confined cells, and the cells its proposals touch.
    pub ccap: u32,
    pub tcap: u32,
    /// The unplaced list, entries.
    pub ucap: u32,
    /// The CPU's writes a tick, u32 words (3 a column, 2 a cell); past it, a full upload.
    pub wcap: u32,
    /// Spring sources a substep, at most.
    pub sources: u32,
    pub phases: Phases,
    /// The water audit ([`Tick::audit`]): the device's water summed after every phase. A pass
    /// over every cell a phase, so for diagnosis only.
    pub audit: bool,
}

impl Options {
    /// Sized for a world of `plane` columns `height` tall.
    pub fn for_world(plane: usize, height: usize, max_steps: u32) -> Options {
        let cells = (plane * height) as u64;
        Options {
            profile: false,
            recorded: max_steps.max(1),
            cap: (cells / 16).clamp(1 << 16, 1 << 23) as u32,
            ccap: (cells / 64).clamp(1 << 14, 1 << 22) as u32,
            tcap: (cells / 16).clamp(1 << 16, 1 << 23) as u32,
            ucap: 4096,
            wcap: (cells / 16).clamp(1 << 16, 1 << 24) as u32,
            sources: 8,
            phases: Phases::ALL,
            audit: false,
        }
    }
}

/// The rules' numbers for a [`GpuWater`].
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub pipes: PipeParams,
    /// The pipes' hydraulic substep, s.
    pub dt: f64,
    pub substeps: u32,
    /// The local rule's spreading depth, units.
    pub min_spread_units: u32,
    /// Cells a face a substep (0: none).
    pub transfer_cap: f64,
    pub pool_cap: u32,
}

/// The infiltration table: per column the first entry (`plane + 1`), per entry the row of the
/// wet cell over a permeable soil run and the run's flux a substep, units.
#[derive(Clone, Copy, Debug)]
pub struct Infil<'a> {
    pub offsets: &'a [u32],
    pub rows: &'a [u32],
    pub flux: &'a [u32],
}

/// What a tick takes from the CPU.
#[derive(Clone, Copy, Debug, Default)]
pub struct TickIn<'a> {
    /// The closed budget's reserved rain, units, spread over the sky cells.
    pub rain_units: u64,
    /// The open budget's rain a sky cell, units.
    pub rain_open_units: u32,
    /// Evaporation a sky-open surface, units.
    pub evap_units: u32,
    /// Per substep, `n_sources` of `(x, y, z, want lo, want hi)`; `x = u32::MAX` is none.
    pub sources: &'a [[u32; 5]],
    pub n_sources: u32,
    /// Each infiltration entry's room this tick, units.
    pub rooms: &'a [u32],
    /// The CPU's writes: `(column, first pair, pairs)` and the pairs `(row, units)`.
    pub groups: &'a [[u32; 3]],
    pub pairs: &'a [[u32; 2]],
}

use cubarium_voxel::water::gpu::Fills;

struct Readback {
    tick: Tick,
    fills: Fills,
    checkpoint: Option<wgpu::BufferView>,
}

/// A tick submitted and its maps requested, for [`GpuWater::collect`]: the submission, where
/// each region lies in the staging buffer, and what the submitter knew.
pub(crate) struct Submitted {
    t: Tick,
    sub: wgpu::SubmissionIndex,
    span: u64,
    est: u32,
    steps: Vec<(Kernel, How)>,
    checkpoint: bool,
    q_used: u32,
    profile: bool,
    substeps: usize,
    n_src: usize,
    ucap: u64,
    got_words: u64,
    q_bytes: u64,
    /// Staging offsets: the glob, unplaced, spring, got, discharges, deltas.
    at: [u64; 6],
    /// The submitter's own wall time.
    took: Duration,
}

/// What one tick did and cost.
#[derive(Clone, Debug, Default)]
pub struct Tick {
    /// Cells actually delivered to the mirror (all cells after delta overflow).
    pub scattered_cells: usize,
    /// Pre-upload fills retained for the overlapped biological reader.
    pub saved_fills: usize,
    /// Whether a biological reader ran between submission and the readback join.
    pub overlapped_read: bool,
    /// Columns visited to settle infiltration into the CPU soil.
    pub infiltration_columns: usize,
    /// Soil capacities recalculated for the room upload.
    pub room_entries: usize,
    /// Bytes explicitly copied from the pipes into tick staging.
    pub discharge_readback_bytes: u64,
    /// GPU time from the first pass's start to the last pass's end, ms (timestamps).
    pub gpu_ms: f64,
    /// The copies back, ms (timestamps; 0 without encoder stamps).
    pub copy_ms: f64,
    /// Wall time to record and upload, ms.
    pub upload_ms: f64,
    /// Wall time waiting at the readback join after the optional biological reader, ms.
    pub wait_ms: f64,
    /// Wall time to scatter the deltas into the mirror, ms.
    pub scatter_ms: f64,
    /// Wall time of the water call, excluding the optional biological reader, ms.
    pub wall_ms: f64,
    /// Cells written this tick (delta entries).
    pub deltas: u32,
    /// The CPU's writes applied (cells), and bytes uploaded for them.
    pub writes: u32,
    pub upload_bytes: u64,
    /// Readback bytes copied over the bus.
    pub bytes: u64,
    /// Extra syncs this tick (the delta list outgrew the copy estimate).
    pub resyncs: u32,
    /// The delta list overflowed its capacity: the mirror was refreshed whole.
    pub full_refresh: bool,
    /// Pipe steps run over the tick's substeps, and substeps whose plan wanted more steps than
    /// were recorded.
    pub steps: u32,
    pub overflow: u32,
    /// Rain credited, evaporated, infiltrated, units.
    pub rain_units: u64,
    pub evap_units: u64,
    pub infil_units: u64,
    /// Per source (substep-major): placed, units.
    pub placed: Vec<u64>,
    /// Per infiltration entry: what entered, units.
    pub got: Vec<u32>,
    /// What full columns could not take (column, units), and what the list had no room for.
    pub unplaced: Vec<(u32, u64)>,
    pub unplaced_rest: u64,
    /// The faces' discharges (`+x`, `+z`, m²/s) and the fastest face.
    pub q: Vec<[f32; 2]>,
    pub speed: f32,
    /// Units a take or a commit could not find: never expected (a conservation break).
    pub short: u64,
    /// The local rule: units moved, proposals that moved water, the most confined and touched
    /// slots a substep wanted, substeps that outgrew them, and proposal sums that wrapped.
    pub lr_moved: u64,
    pub lr_edges: u32,
    pub cmax: u32,
    pub tmax: u32,
    pub cover: u32,
    pub tover: u32,
    pub pwrap: u32,
    /// Dispatches recorded, and how many of them had workgroups (the rest are pipe steps past
    /// the plan's count).
    pub dispatches: u32,
    pub live_dispatches: u32,
    /// Per kernel, ms (profile mode), in [`GpuWater::kernel_names`] order.
    pub kernels: Vec<f64>,
    /// The water audit ([`Options::audit`]).
    pub audit: Option<Audit>,
    /// The device's `glob` words as read back (diagnostic: the tick's counters raw).
    pub glob: Vec<u32>,
}

/// **Where the device's water went in one tick** ([`Options::audit`]): its total at the tick's
/// start (before the CPU's writes) and each phase's change to it, units. What each phase should
/// change it by: the writes what the CPU wrote, rain [`Tick::rain_units`], evaporation
/// `-evap_units`, infiltration `-infil_units`, fall nothing, the spring the sum of
/// [`Tick::placed`], the pipes and the local rule together minus what they could not place
/// ([`Tick::unplaced`] and `unplaced_rest`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Audit {
    pub start: u64,
    /// Writes, rain, evaporation, infiltration, fall, the spring, the pipes, the local rule.
    pub phases: [i64; 8],
    /// The world's water as the CPU sent it, units (the leg fills it in): what the device holds
    /// after the writes when the mirror and the journal are whole (`start + phases[0]`).
    pub world: Option<u64>,
}

impl Audit {
    pub const PHASES: [&'static str; 8] = ["writes", "rain", "evap", "infil", "fall", "spring", "pipes", "local"];

    /// The device's total at the tick's end, units.
    pub fn end(&self) -> u64 {
        self.phases.iter().fold(self.start, |t, &d| t.wrapping_add_signed(d))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kernel {
    TickBegin,
    ApplyWrites,
    RainCount,
    RainPlan,
    RainAdd,
    RainAddOpen,
    Evaporate,
    Infiltrate,
    Fall,
    Spring,
    ScanFirst,
    Scan,
    Plan,
    Faces,
    Limit,
    Apply,
    LrBegin,
    LrHeads,
    LrDriveA,
    LrDriveB,
    LrMark,
    LrSlots,
    LrPropose,
    LrMove,
    LrCommit,
    Compact,
    PublishQ,
    AuditZero,
    AuditSum,
    AuditStart,
    AuditWrites,
    AuditRain,
    AuditEvap,
    AuditInfil,
    AuditFall,
    AuditSpring,
    AuditPipes,
    AuditLocal,
}

impl Kernel {
    const ALL: [Kernel; 38] = [
        Kernel::TickBegin,
        Kernel::ApplyWrites,
        Kernel::RainCount,
        Kernel::RainPlan,
        Kernel::RainAdd,
        Kernel::RainAddOpen,
        Kernel::Evaporate,
        Kernel::Infiltrate,
        Kernel::Fall,
        Kernel::Spring,
        Kernel::ScanFirst,
        Kernel::Scan,
        Kernel::Plan,
        Kernel::Faces,
        Kernel::Limit,
        Kernel::Apply,
        Kernel::LrBegin,
        Kernel::LrHeads,
        Kernel::LrDriveA,
        Kernel::LrDriveB,
        Kernel::LrMark,
        Kernel::LrSlots,
        Kernel::LrPropose,
        Kernel::LrMove,
        Kernel::LrCommit,
        Kernel::Compact,
        Kernel::PublishQ,
        Kernel::AuditZero,
        Kernel::AuditSum,
        Kernel::AuditStart,
        Kernel::AuditWrites,
        Kernel::AuditRain,
        Kernel::AuditEvap,
        Kernel::AuditInfil,
        Kernel::AuditFall,
        Kernel::AuditSpring,
        Kernel::AuditPipes,
        Kernel::AuditLocal,
    ];

    fn entry(self) -> &'static str {
        match self {
            Kernel::TickBegin => "tick_begin",
            Kernel::ApplyWrites => "apply_writes",
            Kernel::RainCount => "rain_count",
            Kernel::RainPlan => "rain_plan",
            Kernel::RainAdd => "rain_add",
            Kernel::RainAddOpen => "rain_add_open",
            Kernel::Evaporate => "evaporate",
            Kernel::Infiltrate => "infiltrate",
            Kernel::Fall => "fall",
            Kernel::Spring => "spring",
            Kernel::ScanFirst => "scan_first",
            Kernel::Scan => "scan",
            Kernel::Plan => "plan",
            Kernel::Faces => "faces",
            Kernel::Limit => "limit",
            Kernel::Apply => "apply",
            Kernel::LrBegin => "lr_begin",
            Kernel::LrHeads => "lr_heads",
            Kernel::LrDriveA => "lr_drive_a",
            Kernel::LrDriveB => "lr_drive_b",
            Kernel::LrMark => "lr_mark",
            Kernel::LrSlots => "lr_slots",
            Kernel::LrPropose => "lr_propose",
            Kernel::LrMove => "lr_move",
            Kernel::LrCommit => "lr_commit",
            Kernel::Compact => "compact",
            Kernel::PublishQ => "publish_q",
            Kernel::AuditZero => "audit_zero",
            Kernel::AuditSum => "audit_sum",
            Kernel::AuditStart => "audit_start",
            Kernel::AuditWrites => "audit_writes",
            Kernel::AuditRain => "audit_rain",
            Kernel::AuditEvap => "audit_evap",
            Kernel::AuditInfil => "audit_infil",
            Kernel::AuditFall => "audit_fall",
            Kernel::AuditSpring => "audit_spring",
            Kernel::AuditPipes => "audit_pipes",
            Kernel::AuditLocal => "audit_local",
        }
    }

    /// Writes the indirect arguments (group 1).
    fn writes_args(self) -> bool {
        self == Kernel::Plan
    }
}

#[derive(Clone, Copy, Debug)]
enum How {
    Direct(u32),
    /// Byte offset into the indirect buffer.
    Indirect(u64),
}

const GLOB_WORDS: usize = 64;
const GLOB_BYTES: u64 = GLOB_WORDS as u64 * 4;
const G_SPEED: usize = 1;
const G_DELTAS: usize = 4;
const G_UNPLACED: usize = 5;
const G_STEPS_TOTAL: usize = 7;
const G_OVERFLOW: usize = 8;
const G_UNPL_N: usize = 9;
const G_SHORT: usize = 11;
const G_RAIN_GOT: usize = 16;
const G_EVAP: usize = 22;
const G_INFIL: usize = 24;
const G_COVER: usize = 28;
const G_TOVER: usize = 29;
const G_PWRAP: usize = 30;
const G_LR_MOVED: usize = 31;
const G_LR_EDGES: usize = 33;
const G_CMAX: usize = 34;
const G_TMAX: usize = 35;
const G_AUDIT_START: usize = 40;
const G_AUDIT_PHASES: usize = 42;
/// Where the spring's sources sit in `io`, words a source.
const SOURCE_WORDS: usize = 8;

/// `io`'s regions, u32 offsets.
#[derive(Clone, Copy, Debug)]
struct Io {
    unplaced: u32,
    spring: u32,
    infil_off: u32,
    infil: u32,
    room: u32,
    got: u32,
    writes: u32,
    len: u32,
    infil_cap: u32,
    q_dirty: u32,
}

impl Io {
    fn new(opts: &Options, plane: usize, infil_cap: usize) -> Io {
        let mut at = 2 * opts.cap as usize;
        let mut take = |n: usize| {
            let o = at;
            at += n;
            o as u32
        };
        let unplaced = take(3 * opts.ucap as usize);
        let spring = take(MAX_SUBSTEPS as usize * opts.sources as usize * SOURCE_WORDS);
        let infil_off = take(plane + 1);
        let infil = take(2 * infil_cap);
        let room = take(infil_cap);
        let got = take(infil_cap);
        let writes = take(opts.wcap as usize);
        let q_dirty = take(plane);
        Io {
            unplaced,
            spring,
            infil_off,
            infil,
            room,
            got,
            writes,
            len: at as u32,
            infil_cap: infil_cap as u32,
            q_dirty,
        }
    }
}

/// The last completed checkpoint remains mapped while the device writes the other
/// one. A failed submission can therefore fall back without reading the failed device.
struct PipeCheckpoint {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    mapped: bool,
}

/// The GPU water state and its kernels.
pub struct GpuWater {
    device: wgpu::Device,
    queue: wgpu::Queue,
    timestamps: bool,
    grid: Grid,
    words: usize,
    plane: usize,
    cells: usize,
    opts: Options,
    rules: Rules,
    io: Io,
    n_infil: u32,
    uniform: wgpu::Buffer,
    free: wgpu::Buffer,
    wet: wgpu::Buffer,
    geo: wgpu::Buffer,
    colinfo: wgpu::Buffer,
    q: wgpu::Buffer,
    glob: wgpu::Buffer,
    iob: wgpu::Buffer,
    staging: wgpu::Buffer,
    bg0: wgpu::BindGroup,
    bg1: wgpu::BindGroup,
    checkpoints: Option<[PipeCheckpoint; 2]>,
    next_checkpoint: usize,
    indirect: wgpu::Buffer,
    pipelines: Vec<(Kernel, wgpu::ComputePipeline)>,
    queries: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
    /// Entries the next tick copies back (grown from the last tick's count).
    estimate: u32,
    /// Bytes on the device, by buffer.
    pub vram: Vec<(&'static str, u64)>,
}

fn words32(grid: Grid) -> usize {
    grid.height.div_ceil(MASK_ROWS)
}

/// The wet rows of `fills`, per column (`words` u32s each).
fn wet_masks(grid: Grid, fills: &[u32]) -> Vec<u32> {
    let (plane, words) = (grid.plane(), words32(grid));
    let mut wet = vec![0u32; plane * words];
    for (i, &u) in fills.iter().enumerate() {
        if u > 0 {
            let (y, col) = (i / plane, i % plane);
            wet[col * words + y / MASK_ROWS] |= 1 << (y % MASK_ROWS);
        }
    }
    wet
}

impl GpuWater {
    /// Upload `fills` (units, one per cell), the faces' discharges `q` (per column, `+x` and
    /// `+z`, m²/s) and the last call's fastest face `speed`, over `terrain`, with the
    /// infiltration table `infil`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        terrain: &Terrain,
        rules: Rules,
        fills: &[u32],
        q: &[[f32; 2]],
        speed: f32,
        infil: Infil<'_>,
        opts: Options,
    ) -> Result<GpuWater> {
        let grid = terrain.grid;
        let (plane, words) = (grid.plane(), terrain.words);
        let cells = grid.cells();
        ensure!(fills.len() == cells && q.len() == plane, "state sizes");
        ensure!(infil.offsets.len() == plane + 1 && infil.rows.len() == infil.flux.len(), "infiltration table sizes");
        ensure!(opts.recorded >= 1 && opts.recorded <= rules.pipes.max_steps.max(1), "recorded steps 1..=max_steps");
        ensure!(rules.substeps >= 1 && rules.substeps <= MAX_SUBSTEPS, "1..={MAX_SUBSTEPS} substeps");
        let device = gpu.device.clone();
        let infil_cap = (infil.rows.len() + infil.rows.len() / 4).max(plane).max(1);
        let io = Io::new(&opts, plane, infil_cap);
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST;
        let mut vram = Vec::new();
        let mut init = |label: &'static str, bytes: &[u8], usage: wgpu::BufferUsages| {
            vram.push((label, bytes.len() as u64));
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage,
            })
        };
        let wet = wet_masks(grid, fills);
        let mut geo_words = terrain.solid.clone();
        geo_words.extend_from_slice(&terrain.soil);
        let uniform = init("params", &[0u8; 192], wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let free = init("free", bytemuck::cast_slice(fills), storage);
        let wetb = init("wet", bytemuck::cast_slice(&wet), storage);
        let geo = init("geo", bytemuck::cast_slice(&geo_words), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let colinfo = init("colinfo", bytemuck::cast_slice(&terrain.colinfo), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let qflat: Vec<f32> = q.iter().flatten().copied().collect();
        let qb = init("q", bytemuck::cast_slice(&qflat), storage);
        let cf = init("cf", &vec![0u8; plane * 16], storage);
        let colu = init("colu", &vec![0u8; plane * 48], storage);
        let masks = init("masks", &vec![0u8; 3 * plane * words * 4], storage);
        let mut g = [0u32; GLOB_WORDS];
        g[G_SPEED] = speed.to_bits();
        let glob = init("glob", bytemuck::cast_slice(&g), storage);
        let iob = init("io", &vec![0u8; io.len as usize * 4], storage);
        // The touched rows, `tcap` touched slots of 4 words (`T_STRIDE` in local.wgsl), the two
        // drive buffers of `ccap` u64s.
        let acc_words = plane * words + 4 * opts.tcap as usize + 4 * opts.ccap as usize;
        let acc = init("acc", &vec![0u8; acc_words * 4], storage);
        let slots = opts.recorded as usize;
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
        let fixed = GLOB_BYTES + Self::fixed_bytes(&io, &opts, rules.substeps, plane);
        let staging_size = fixed + u64::from(opts.cap) * 8;
        vram.push(("staging (host)", staging_size));
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("staging"),
            size: staging_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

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
        let tys = [wgpu::BufferBindingType::Uniform, rw, rw, ro, ro, rw, rw, rw, rw, rw, rw, rw];
        let entries0: Vec<_> = tys.iter().enumerate().map(|(i, &t)| entry(i as u32, t)).collect();
        let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water"),
            entries: &entries0,
        });
        let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water args"),
            entries: &[entry(0, rw)],
        });
        let bufs = [&uniform, &free, &wetb, &geo, &colinfo, &qb, &cf, &colu, &masks, &glob, &iob, &acc];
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
        let checkpoints = device.features().contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS).then(|| {
            std::array::from_fn(|_| {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("committed pipe discharges"),
                    contents: bytemuck::cast_slice(q),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::MAP_READ,
                });
                vram.push(("committed pipe discharges", plane as u64 * 8));
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("publish pipe discharges"),
                    layout: &bgl1,
                    entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
                });
                PipeCheckpoint { buffer, group, mapped: false }
            })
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
                    layout: Some(if k.writes_args() || k == Kernel::PublishQ { &layout1 } else { &layout0 }),
                    module: &module,
                    entry_point: Some(k.entry()),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (k, p)
            })
            .collect();
        gpu.check().context("building the water kernels")?;

        let queries = gpu.timestamps.then(|| {
            let n = 4096u32;
            let qs = device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("water stamps"),
                ty: wgpu::QueryType::Timestamp,
                count: n,
            });
            let resolve = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stamps resolve"),
                size: u64::from(n) * 8,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stamps read"),
                size: u64::from(n) * 8,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (qs, resolve, read)
        });
        let mut w = GpuWater {
            device,
            queue: gpu.queue.clone(),
            timestamps: gpu.timestamps,
            grid,
            words,
            plane,
            cells,
            opts,
            rules,
            io,
            n_infil: 0,
            uniform,
            free,
            wet: wetb,
            geo,
            colinfo,
            q: qb,
            glob,
            iob,
            staging,
            bg0,
            bg1,
            checkpoints,
            next_checkpoint: 0,
            indirect,
            pipelines,
            queries,
            estimate: 1 << 16,
            vram,
        };
        w.set_infiltration(infil)?;
        Ok(w)
    }

    /// Bytes the readback copies besides the glob and the delta list.
    fn fixed_bytes(io: &Io, opts: &Options, substeps: u32, plane: usize) -> u64 {
        let unplaced = 12 * u64::from(opts.ucap);
        let spring = (substeps as usize * opts.sources as usize * SOURCE_WORDS * 4) as u64;
        let got = u64::from(io.infil_cap) * 4;
        let q = plane as u64 * 8;
        unplaced + spring + got + q
    }

    /// The device bytes, all buffers.
    pub fn vram_bytes(&self) -> u64 {
        self.vram.iter().map(|(_, b)| b).sum()
    }

    pub fn grid(&self) -> Grid {
        self.grid
    }

    pub fn rules(&self) -> Rules {
        self.rules
    }

    /// New rules (a config change); the same grid.
    pub fn set_rules(&mut self, rules: Rules) -> Result<()> {
        ensure!(rules.substeps >= 1 && rules.substeps <= MAX_SUBSTEPS, "1..={MAX_SUBSTEPS} substeps");
        ensure!(self.opts.recorded <= rules.pipes.max_steps.max(1), "recorded steps past max_steps");
        self.rules = rules;
        Ok(())
    }

    pub fn options(&self) -> Options {
        self.opts
    }

    /// A terrain edit: the solid and soil rows and the sky floors (the cells' water comes as
    /// the CPU's writes).
    pub fn set_terrain(&mut self, terrain: &Terrain) -> Result<()> {
        ensure!(terrain.grid == self.grid, "the terrain is another grid");
        let mut geo = terrain.solid.clone();
        geo.extend_from_slice(&terrain.soil);
        self.queue.write_buffer(&self.geo, 0, bytemuck::cast_slice(&geo));
        self.queue.write_buffer(&self.colinfo, 0, bytemuck::cast_slice(&terrain.colinfo));
        Ok(())
    }

    /// A new infiltration table (the terrain or the raised lakes moved).
    pub fn set_infiltration(&mut self, infil: Infil<'_>) -> Result<()> {
        ensure!(infil.offsets.len() == self.plane + 1, "infiltration offsets");
        ensure!(infil.rows.len() <= self.io.infil_cap as usize, "the infiltration table outgrew its region ({} > {})", infil.rows.len(), self.io.infil_cap);
        let pairs: Vec<u32> = infil.rows.iter().zip(infil.flux).flat_map(|(&r, &f)| [r, f]).collect();
        self.queue.write_buffer(&self.iob, u64::from(self.io.infil_off) * 4, bytemuck::cast_slice(infil.offsets));
        if !pairs.is_empty() {
            self.queue.write_buffer(&self.iob, u64::from(self.io.infil) * 4, bytemuck::cast_slice(&pairs));
        }
        self.n_infil = infil.rows.len() as u32;
        Ok(())
    }

    /// Whether a table of `entries` fits without a new state.
    pub fn infiltration_fits(&self, entries: usize) -> bool {
        entries <= self.io.infil_cap as usize
    }

    /// Replace every cell's fill (units), the wet masks with them, and the faces' state.
    pub fn upload_all(&mut self, fills: &[u32], q: &[[f32; 2]], speed: f32) -> Result<()> {
        ensure!(fills.len() == self.cells && q.len() == self.plane, "state sizes");
        self.queue.write_buffer(&self.free, 0, bytemuck::cast_slice(fills));
        self.queue.write_buffer(&self.wet, 0, bytemuck::cast_slice(&wet_masks(self.grid, fills)));
        let qflat: Vec<f32> = q.iter().flatten().copied().collect();
        self.queue.write_buffer(&self.q, 0, bytemuck::cast_slice(&qflat));
        if self.checkpoints.is_some() {
            self.queue.write_buffer(&self.iob, u64::from(self.io.q_dirty) * 4, bytemuck::cast_slice(&vec![2u32; self.plane]));
        }
        self.queue.write_buffer(&self.glob, G_SPEED as u64 * 4, bytemuck::bytes_of(&speed.to_bits()));
        Ok(())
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
        } else if k == Kernel::PublishQ {
            let slots = self.checkpoints.as_ref().expect("mapped pipe checkpoints");
            pass.set_bind_group(1, &slots[self.next_checkpoint].group, &[]);
        }
        match how {
            How::Direct(n) => pass.dispatch_workgroups(n, 1, 1),
            How::Indirect(off) => pass.dispatch_workgroups_indirect(&self.indirect, off),
        }
        if k.writes_args() || k == Kernel::PublishQ {
            // The indirect buffer leaves the pass's bindings before any dispatch reads it as
            // arguments.
            pass.set_bind_group(1, None::<&wgpu::BindGroup>, &[]);
        }
    }

    fn params_words(&self, input: &TickIn<'_>, n_groups: u32) -> [u32; 48] {
        let r = &self.rules;
        let p = &r.pipes;
        let grid = self.grid;
        let to_unit = |cells: f64| (cells.max(0.0) * f64::from(ONE)).round() as u32;
        let f = |v: f64| (v as f32).to_bits();
        [
            self.plane as u32,
            grid.width as u32,
            grid.depth as u32,
            grid.height as u32,
            u32::from(grid.wrap_z),
            self.words as u32,
            self.plane.div_ceil(64) as u32,
            self.opts.cap,
            f(r.dt),
            f(p.voxel_m),
            f(p.cfl),
            f(p.theta),
            f(p.manning[0]),
            f(p.manning[1]),
            f(p.retain[0]),
            f(p.retain[1]),
            to_unit(p.retain[0]),
            to_unit(p.retain[1]),
            f(p.froude_max),
            f(p.damping),
            f(p.damping_depth),
            f(p.deadband),
            f(p.hold),
            f(p.q_stop),
            p.max_steps.max(1),
            self.opts.recorded,
            r.min_spread_units,
            f(r.transfer_cap),
            self.opts.ccap,
            self.opts.tcap,
            self.io.unplaced,
            self.opts.ucap,
            self.io.writes,
            n_groups,
            self.io.infil_off,
            self.io.infil,
            self.n_infil,
            self.io.spring,
            input.n_sources,
            r.pool_cap,
            input.rain_units as u32,
            (input.rain_units >> 32) as u32,
            input.rain_open_units,
            input.evap_units,
            r.substeps,
            self.io.room,
            self.io.got,
            if self.checkpoints.is_some() { self.io.q_dirty } else { 0 },
        ]
    }

    /// The tick's dispatches.
    fn record_steps(&self, input: &TickIn<'_>, n_groups: u32) -> Vec<(Kernel, How)> {
        let ph = self.opts.phases;
        let groups = self.plane.div_ceil(64) as u32;
        // The audit's book after a phase: the device's water summed, then booked to `book`.
        let audit = self.opts.audit;
        let book = |steps: &mut Vec<(Kernel, How)>, book: Kernel| {
            if audit {
                steps.push((Kernel::AuditZero, How::Direct(1)));
                steps.push((Kernel::AuditSum, How::Direct(groups)));
                steps.push((book, How::Direct(1)));
            }
        };
        let mut steps = vec![(Kernel::TickBegin, How::Direct(1))];
        book(&mut steps, Kernel::AuditStart);
        if ph.writes && n_groups > 0 {
            steps.push((Kernel::ApplyWrites, How::Direct(n_groups.div_ceil(64))));
            book(&mut steps, Kernel::AuditWrites);
        }
        if ph.sky {
            if input.rain_units > 0 {
                steps.push((Kernel::RainCount, How::Direct(groups)));
                for _ in 0..4 {
                    steps.push((Kernel::RainPlan, How::Direct(1)));
                    steps.push((Kernel::RainAdd, How::Direct(groups)));
                }
                steps.push((Kernel::RainPlan, How::Direct(1)));
            } else if input.rain_open_units > 0 {
                steps.push((Kernel::RainCount, How::Direct(groups)));
                steps.push((Kernel::RainAddOpen, How::Direct(groups)));
            }
            if input.rain_units > 0 || input.rain_open_units > 0 {
                book(&mut steps, Kernel::AuditRain);
            }
            if input.evap_units > 0 {
                steps.push((Kernel::Evaporate, How::Direct(groups)));
                book(&mut steps, Kernel::AuditEvap);
            }
        }
        let rec = u64::from(self.opts.recorded);
        for _ in 0..self.rules.substeps {
            if ph.infiltrate && self.n_infil > 0 {
                steps.push((Kernel::Infiltrate, How::Direct(groups)));
                book(&mut steps, Kernel::AuditInfil);
            }
            if ph.fall {
                steps.push((Kernel::Fall, How::Direct(groups)));
                book(&mut steps, Kernel::AuditFall);
            }
            if ph.spring && input.n_sources > 0 {
                steps.push((Kernel::Spring, How::Direct(1)));
                book(&mut steps, Kernel::AuditSpring);
            }
            if ph.pipes {
                steps.push((Kernel::ScanFirst, How::Direct(groups)));
                steps.push((Kernel::Plan, How::Direct(1)));
                for k in 0..rec {
                    let every = if k == 0 { How::Direct(groups) } else { How::Indirect(k * 12) };
                    if k > 0 {
                        steps.push((Kernel::Scan, every));
                    }
                    steps.push((Kernel::Faces, every));
                    steps.push((Kernel::Limit, every));
                    steps.push((Kernel::Apply, every));
                }
                book(&mut steps, Kernel::AuditPipes);
            }
            if ph.local {
                steps.push((Kernel::LrBegin, How::Direct(1)));
                steps.push((Kernel::LrHeads, How::Direct(groups)));
                for _ in 0..cubarium_rules::water::HEAD_PASSES / 2 {
                    steps.push((Kernel::LrDriveA, How::Direct(groups)));
                    steps.push((Kernel::LrDriveB, How::Direct(groups)));
                }
                for k in [Kernel::LrMark, Kernel::LrSlots, Kernel::LrPropose, Kernel::LrMove, Kernel::LrCommit] {
                    steps.push((k, How::Direct(groups)));
                }
                book(&mut steps, Kernel::AuditLocal);
            }
        }
        steps.push((Kernel::Compact, How::Direct(groups)));
        steps
    }

    /// One tick, then the one readback: every cell the tick wrote goes to `scatter(cell, units)`.
    pub fn tick(&mut self, gpu: &Gpu, input: &TickIn<'_>, mut scatter: impl FnMut(usize, u32)) -> Result<Tick> {
        let Readback { mut tick, fills, .. } = self.tick_while(gpu, input, false, || {})?;
        let start = Instant::now();
        match fills {
            Fills::Cells(pairs) => {
                for [i, u] in pairs { scatter(i as usize, u); }
            }
            Fills::All(all) => {
                for (i, u) in all.into_iter().enumerate() { scatter(i, u); }
            }
        }
        tick.scatter_ms += start.elapsed().as_secs_f64() * 1e3;
        tick.wall_ms += start.elapsed().as_secs_f64() * 1e3;
        Ok(tick)
    }

    fn tick_while(&mut self, gpu: &Gpu, input: &TickIn<'_>, defer_q: bool, read: impl FnOnce()) -> Result<Readback> {
        let sent = self.submit(input, defer_q)?;
        read();
        self.collect(gpu, sent)
    }

    /// The device's half of a tick that needs no world: the uploads, the encoding and the
    /// submission with its maps requested ([`GpuWater::collect`] joins it). GPU-BOOKENDS: the leg
    /// runs it beside the frozen reader, on another thread; only this water's own buffers and
    /// its queue are touched, and nothing the reader reads.
    pub(crate) fn submit(&mut self, input: &TickIn<'_>, defer_q: bool) -> Result<Submitted> {
        let start = Instant::now();
        let substeps = self.rules.substeps as usize;
        let n_src = input.n_sources as usize;
        ensure!(input.n_sources <= self.opts.sources, "{} spring sources a substep, room for {}", input.n_sources, self.opts.sources);
        ensure!(input.sources.len() == substeps * n_src, "sources: {} for {} substeps of {n_src}", input.sources.len(), substeps);
        ensure!(input.rooms.len() == self.n_infil as usize, "rooms: {} for {} entries", input.rooms.len(), self.n_infil);
        let n_groups = input.groups.len() as u32;
        let write_words = 3 * input.groups.len() + 2 * input.pairs.len();
        ensure!(write_words <= self.opts.wcap as usize, "the CPU's writes outgrew their region: upload everything instead");
        let mut t = Tick::default();
        cubarium_voxel::voxel_seq!(seq, "gpu.upload");

        // Uploads: the uniform, the writes, the rooms (and a cleared got), the spring.
        let pw = self.params_words(input, n_groups);
        self.queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&pw));
        if write_words > 0 {
            // The groups, then the pairs after them (straight from the caller's slices: no
            // repacking).
            let at = u64::from(self.io.writes) * 4;
            self.queue.write_buffer(&self.iob, at, bytemuck::cast_slice(input.groups));
            if !input.pairs.is_empty() {
                self.queue.write_buffer(&self.iob, at + input.groups.len() as u64 * 12, bytemuck::cast_slice(input.pairs));
            }
            t.writes = input.pairs.len() as u32;
            t.upload_bytes += write_words as u64 * 4;
        }
        if self.n_infil > 0 {
            self.queue.write_buffer(&self.iob, u64::from(self.io.room) * 4, bytemuck::cast_slice(input.rooms));
            t.upload_bytes += u64::from(self.n_infil) * 4;
        }
        if n_src > 0 {
            let mut words = vec![0u32; substeps * n_src * SOURCE_WORDS];
            for (k, s) in input.sources.iter().enumerate() {
                words[k * SOURCE_WORDS..k * SOURCE_WORDS + 5].copy_from_slice(s);
            }
            self.queue.write_buffer(&self.iob, u64::from(self.io.spring) * 4, bytemuck::cast_slice(&words));
            t.upload_bytes += words.len() as u64 * 4;
        }

        cubarium_voxel::voxel_seq_next!(seq, "gpu.encode");
        let mut steps = self.record_steps(input, n_groups);
        let checkpoint = defer_q && self.checkpoints.is_some();
        if checkpoint {
            let slots = self.checkpoints.as_mut().expect("checkpoints available");
            let slot = &mut slots[self.next_checkpoint];
            if slot.mapped {
                slot.buffer.unmap();
                slot.mapped = false;
            }
            steps.push((Kernel::PublishQ, How::Direct(self.plane.div_ceil(64) as u32)));
        }
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("water tick") });
        if self.n_infil > 0 {
            enc.clear_buffer(&self.iob, u64::from(self.io.got) * 4, Some(u64::from(self.n_infil) * 4));
        }
        let stamps = self.queries.as_ref().filter(|_| self.timestamps);
        let mut q_used = 0u32;
        let profile = self.opts.profile && steps.len() * 2 + 4 <= 4096;
        if let Some((qs, ..)) = stamps.filter(|_| profile) {
            for (j, &(k, how)) in steps.iter().enumerate() {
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
            q_used = 2 * steps.len() as u32;
        } else {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water tick"),
                timestamp_writes: stamps.map(|(qs, ..)| wgpu::ComputePassTimestampWrites {
                    query_set: qs,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
            });
            for &(k, how) in &steps {
                self.dispatch(&mut pass, k, how);
            }
            drop(pass);
            if stamps.is_some() {
                q_used = 2;
            }
        }
        // The readback: the glob, the fixed regions, then the delta list's estimate.
        let est = self.estimate.min(self.opts.cap);
        if let Some((qs, ..)) = stamps {
            enc.write_timestamp(qs, q_used);
        }
        let ucap = u64::from(self.opts.ucap);
        let spring_words = (substeps * n_src * SOURCE_WORDS) as u64;
        let got_words = u64::from(self.n_infil);
        let mut at = 0u64;
        let mut copy = |enc: &mut wgpu::CommandEncoder, src: &wgpu::Buffer, from: u64, bytes: u64| -> u64 {
            let here = at;
            if bytes > 0 {
                enc.copy_buffer_to_buffer(src, from, &self.staging, here, bytes);
            }
            at += bytes.div_ceil(4) * 4;
            here
        };
        let o_glob = copy(&mut enc, &self.glob, 0, GLOB_BYTES);
        let o_unpl = copy(&mut enc, &self.iob, u64::from(self.io.unplaced) * 4, 12 * ucap);
        let o_spring = copy(&mut enc, &self.iob, u64::from(self.io.spring) * 4, spring_words * 4);
        let o_got = copy(&mut enc, &self.iob, u64::from(self.io.got) * 4, got_words * 4);
        let q_bytes = if checkpoint { 0 } else { self.plane as u64 * 8 };
        let o_q = copy(&mut enc, &self.q, 0, q_bytes);
        t.discharge_readback_bytes = q_bytes;
        let o_deltas = copy(&mut enc, &self.iob, 0, u64::from(est) * 8);
        let span = at;
        if let Some((qs, resolve, read)) = stamps {
            enc.write_timestamp(qs, q_used + 1);
            let n = q_used + 2;
            enc.resolve_query_set(qs, 0..n, resolve, 0);
            enc.copy_buffer_to_buffer(resolve, 0, read, 0, u64::from(n) * 8);
        }
        t.upload_ms = start.elapsed().as_secs_f64() * 1e3;
        cubarium_voxel::voxel_seq_next!(seq, "gpu.finish_enc");
        let commands = enc.finish();
        cubarium_voxel::voxel_seq_next!(seq, "gpu.submit");
        let sub = self.queue.submit([commands]);
        cubarium_voxel::voxel_seq_next!(seq, "gpu.map");
        self.staging.slice(..span).map_async(wgpu::MapMode::Read, |_| {});
        if let Some((_, _, read)) = stamps {
            read.slice(..u64::from(q_used + 2) * 8).map_async(wgpu::MapMode::Read, |_| {});
        }
        if checkpoint {
            let slot = &self.checkpoints.as_ref().unwrap()[self.next_checkpoint];
            slot.buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        }
        #[cfg(feature = "profile")]
        drop(seq);
        Ok(Submitted {
            t, sub, span, est, steps, checkpoint, q_used, profile, substeps, n_src, ucap, got_words, q_bytes,
            at: [o_glob, o_unpl, o_spring, o_got, o_q, o_deltas],
            took: start.elapsed(),
        })
    }

    /// The tick's join: waits for the submission [`GpuWater::submit`] made, then reads it back.
    pub(crate) fn collect(&mut self, gpu: &Gpu, sent: Submitted) -> Result<Readback> {
        let start = Instant::now();
        let Submitted { mut t, sub, span, est, steps, checkpoint, q_used, profile, substeps, n_src, ucap, got_words, q_bytes, at, took } = sent;
        let [o_glob, o_unpl, o_spring, o_got, o_q, o_deltas] = at;
        let stamps = self.queries.as_ref().filter(|_| self.timestamps);
        let joined = Instant::now();
        cubarium_voxel::voxel_spot!("gpu.wait", { gpu.wait(sub) })?;
        gpu.check()?;
        t.wait_ms = joined.elapsed().as_secs_f64() * 1e3;
        #[cfg(feature = "profile")]
        let _decode = cubarium_voxel::profile::spot::start("gpu.unpack");
        t.dispatches = steps.len() as u32;
        t.bytes = span;
        let n;
        let t_scatter;
        let mut pairs = Vec::new();
        let mut full = None;
        {
            let view = self.staging.slice(..span).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
            let words: &[u32] = bytemuck::cast_slice(&view);
            let g = |k: usize| words[o_glob as usize / 4 + k];
            let g64 = |k: usize| u64::from(g(k)) | (u64::from(g(k + 1)) << 32);
            n = g(G_DELTAS);
            t.deltas = n;
            t.steps = g(G_STEPS_TOTAL);
            t.overflow = g(G_OVERFLOW);
            t.short = g64(G_SHORT);
            t.rain_units = g64(G_RAIN_GOT);
            t.evap_units = g64(G_EVAP);
            t.infil_units = g64(G_INFIL);
            t.unplaced_rest = g64(G_UNPLACED);
            t.cover = g(G_COVER);
            t.tover = g(G_TOVER);
            t.pwrap = g(G_PWRAP);
            t.lr_moved = g64(G_LR_MOVED);
            t.lr_edges = g(G_LR_EDGES);
            t.cmax = g(G_CMAX);
            t.tmax = g(G_TMAX);
            t.speed = f32::from_bits(g(G_SPEED));
            t.glob = (0..GLOB_WORDS).map(g).collect();
            if self.opts.audit {
                t.audit = Some(Audit {
                    start: g64(G_AUDIT_START),
                    phases: core::array::from_fn(|k| g64(G_AUDIT_PHASES + 2 * k) as i64),
                    world: None,
                });
            }
            let n_unpl = (g(G_UNPL_N) as u64).min(ucap) as usize;
            let u0 = o_unpl as usize / 4;
            t.unplaced = (0..n_unpl)
                .map(|j| {
                    let e = &words[u0 + 3 * j..u0 + 3 * j + 3];
                    (e[0], u64::from(e[1]) | (u64::from(e[2]) << 32))
                })
                .collect();
            let s0 = o_spring as usize / 4;
            t.placed = (0..substeps * n_src)
                .map(|k| {
                    let e = &words[s0 + k * SOURCE_WORDS..s0 + (k + 1) * SOURCE_WORDS];
                    u64::from(e[5]) | (u64::from(e[6]) << 32)
                })
                .collect();
            t.got = words[o_got as usize / 4..o_got as usize / 4 + got_words as usize].to_vec();
            let qw: &[f32] = bytemuck::cast_slice(&words[o_q as usize / 4..o_q as usize / 4 + q_bytes as usize / 4]);
            t.q = qw.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
            t_scatter = Instant::now();
            let got = n.min(est) as usize;
            let d0 = o_deltas as usize / 4;
            if n <= self.opts.cap {
                pairs.reserve_exact(n as usize);
                pairs.extend_from_slice(bytemuck::cast_slice(&words[d0..d0 + 2 * got]));
            }
        }
        self.staging.unmap();
        if let Some((_, _, read)) = stamps {
            {
                let view = read.slice(..u64::from(q_used + 2) * 8).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
                let ts: &[u64] = bytemuck::cast_slice(&view);
                let period = f64::from(self.queue.get_timestamp_period()) / 1e6;
                let ms = |a: u64, b: u64| b.saturating_sub(a) as f64 * period;
                t.gpu_ms = ms(ts[0], ts[q_used as usize - 1]);
                t.copy_ms = ms(ts[q_used as usize], ts[q_used as usize + 1]);
                if profile {
                    let mut per = vec![0.0; Kernel::ALL.len()];
                    for (j, &(k, _)) in steps.iter().enumerate() {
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
                enc.copy_buffer_to_buffer(&self.iob, from, &self.staging, 0, len);
                let sub = self.queue.submit([enc.finish()]);
                self.staging.slice(..len).map_async(wgpu::MapMode::Read, |_| {});
                gpu.wait(sub)?;
                {
                    let view = self.staging.slice(..len).get_mapped_range().map_err(|e| anyhow::anyhow!("map: {e:?}"))?;
                    pairs.extend_from_slice(bytemuck::cast_slice(&view));
                }
                self.staging.unmap();
                t.resyncs = 1;
                t.bytes += len;
            } else {
                t.full_refresh = true;
                full = Some(self.read_free(gpu)?);
                t.bytes += self.cells as u64 * 4;
            }
        }
        t.scatter_ms = t_scatter.elapsed().as_secs_f64() * 1e3;
        self.estimate = n.saturating_add(n / 4).saturating_add(4096).max(1 << 16).min(self.opts.cap);
        t.live_dispatches = t.dispatches;
        if self.opts.phases.pipes {
            let planned = self.rules.substeps * self.opts.recorded;
            let empty = planned - t.steps.min(planned);
            t.live_dispatches = t.dispatches.saturating_sub(empty * 4);
        }
        t.wall_ms = (took + start.elapsed()).as_secs_f64() * 1e3;
        t.scattered_cells = full.as_ref().map_or(pairs.len(), Vec::len);
        let mapped = if checkpoint {
            let slot = &mut self.checkpoints.as_mut().unwrap()[self.next_checkpoint];
            let view = slot.buffer.slice(..).get_mapped_range().context("map committed discharges")?;
            slot.mapped = true;
            self.next_checkpoint ^= 1;
            Some(view)
        } else { None };
        Ok(Readback { tick: t, fills: full.map_or_else(|| Fills::Cells(pairs), Fills::All), checkpoint: mapped })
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

    /// The whole free-water state, units (one 4-byte word a cell).
    pub fn read_free(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let bytes = self.read_buffer(gpu, &self.free, self.cells as u64 * 4)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }

    /// The wet masks, `words` u32 a column.
    pub fn read_wet(&self, gpu: &Gpu) -> Result<Vec<u32>> {
        let bytes = self.read_buffer(gpu, &self.wet, (self.plane * self.words) as u64 * 4)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }

    /// The faces' discharges, m²/s, per column (`+x`, `+z`).
    pub fn read_q(&self, gpu: &Gpu) -> Result<Vec<[f32; 2]>> {
        let bytes = self.read_buffer(gpu, &self.q, self.plane as u64 * 8)?;
        Ok(bytemuck::cast_slice(&bytes).to_vec())
    }
}
