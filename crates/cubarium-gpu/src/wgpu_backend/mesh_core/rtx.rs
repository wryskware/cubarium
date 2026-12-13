//! The mesh path's sun ray traced by the RTX cores against triangle BLASes built from
//! [`MeshCore`]'s chunk meshes, instead of its brick march: RTX-MESH's bake-off (2026-10-20),
//! made the app's sun by RTX-APP (Wrysk, 2026-10-20: "yes enable in app"). On any device
//! opened with ray queries ([`Gpu::ray_queries`]: the app's where the adapter has them and the
//! app allows them, or RTX-TRIAL's own); built only with the `rtx` feature.
//!
//! - **Acceleration structures**: one BLAS per 2 x 4 x 2 group of terrain chunks. Each
//!   nonempty chunk contributes one opaque geometry straight from the mesh pool (Float32x3
//!   positions and the shared u16 quad index). The TLAS repeats groups across the ring's laps
//!   (the first lap and enough either side for a SUN_MARCH ray, each an instance shifted by
//!   whole laps). A remesh marks its chunks; [`MeshRtx::sync`] rebuilds the BLASes whose
//!   terrain changed (not those where only stamped cells did) and the TLAS.
//! - **What else stops the sun** (logs, interim animals, trunks, crowns: MESH-GLYPHS's stop
//!   cells, [`MeshCore::chunk_cells`]): a second geometry, one BLAS a chunk of the greedy
//!   faces round its runs of stop cells ([`mesher::stop_faces`], from the CPU-side classes:
//!   no GPU classify, no read-back), non-opaque, so the shader sees each run's entry face and
//!   walks the run, weighing each cell the march would (a crown cell its hash lets through, a
//!   soft-marked animal and a cord let it pass; CELL-SHRINK's part-size cells their share).
//! - **Shading** (`shaders/mesh_rtx.wgsl`): the mesh path's shade passes with the core's
//!   `rcSun` swapped for one query over both geometries ([`MeshSun::Hardware`]); for the
//!   bake-off also the terrain query then the march over the bricks holding sun-stopping
//!   parts ([`MeshSun::HardwarePlantMarch`]), and the terrain query alone
//!   ([`MeshSun::HardwareTerrain`], timing only). Compiled ahead of need ([`RtxPipelines`]:
//!   the driver takes about a minute cold), so the free camera draws with the march until
//!   they are ready.
//! - **Probe** ([`MeshRtx::probe`]): AO and reflection rays from the mesh path's surface, by
//!   the march or the hardware, timed and never drawn.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::super::Gpu;
use super::super::render_core::life::fine_hw_sun::FineHwSun;
use super::super::timing::Timing;
use super::super::voxel::VoxelRenderer;
use super::mesher;
use super::water::{WaterPasses, WaterRtx};
use super::{LIGHTING_KINDS, MeshCore, MeshPipelines, Slot, entry, group, layout, uniform};

pub(crate) const RTX: &str = include_str!("../../../shaders/mesh_rtx.wgsl");
/// The longest ray the TLAS's laps must hold, voxels: the sun's SUN_MARCH cell crossings
/// (world.wgsl), and the probe's reflection ray.
pub const REACH: f32 = 128.0;

/// **TRACED-PACE: what the drawn passes trace against the structures**, so that nothing is
/// built that no ray meets: `stops` whether any pass queries the stop faces (mask 2,
/// [`stops_traced`]), `reach` the longest ray any pass casts, voxels (at least [`REACH`]; the
/// water's mirror ray its `reflect_cells`). A lap copy of a chunk farther than `reach` from
/// the first lap is never met and gets no instance ([`lap_reaches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tracing {
    pub stops: bool,
    pub reach: f32,
}

impl Tracing {
    /// Everything as before TRACED-PACE: both geometries, [`REACH`].
    pub const ALL: Tracing = Tracing { stops: true, reach: REACH };
}

/// TRACED-PACE: whether a frame tracing `sun` queries the stop faces: the one-query sun
/// (`MR_SUN` 1) does; the terrain-then-plant-march and the terrain-alone suns do not (their
/// shade, water and probe rays ask for mask 1 alone), save the plants' hardware shade, which
/// traces the stop faces where it is drawn (`plants`) and compiled without the render feed's
/// plant march (`feed_life` false: `build_plant_hw_shade` leaves `MR_SUN` at 1 then).
pub fn stops_traced(sun: MeshSun, plants: bool, feed_life: bool) -> bool {
    match sun {
        MeshSun::Hardware => true,
        MeshSun::HardwarePlantMarch => plants && !feed_life,
        MeshSun::HardwareTerrain | MeshSun::March => false,
    }
}

/// TRACED-PACE: whether the copy of the chunk at chunk coordinates `c` on lap pair `lap`
/// (x, z) can be met by a ray of at most `reach` voxels. Every ray starts on the first lap
/// (`mrLap0`: x in `[0, width)`, z in `[0, depth)`), so it meets nothing outside
/// `(-reach, width + reach)` in x (and likewise in z); a copy whose box (a voxel's margin
/// each side) lies wholly outside that band is never met. The first lap is always reached.
pub(crate) fn lap_reaches(c: [u32; 3], lap: (i32, i32), period: [u32; 2], reach: f32) -> bool {
    let near = |cell: u32, lap: i32, period: u32| {
        if lap == 0 {
            return true;
        }
        let lo = f64::from(cell * mesher::CHUNK) + f64::from(lap) * f64::from(period);
        let hi = lo + f64::from(mesher::CHUNK);
        let r = f64::from(reach) + 1.0;
        lo <= f64::from(period) + r && hi >= -r
    };
    near(c[0], lap.0, period[0]) && near(c[2], lap.1, period[1])
}

/// How the mesh path's sun ray finds what stops it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeshSun {
    /// The core's brick march (the mesh path's own passes).
    March,
    /// One query over the terrain and the sun-stopping cells' faces: the march's picture.
    Hardware,
    /// The hardware's terrain query, then the march over the bricks holding sun-stopping
    /// parts alone: the march's picture too.
    HardwarePlantMarch,
    /// The hardware's terrain query alone (timing only: plants cast no shade).
    HardwareTerrain,
}

impl MeshSun {
    /// The mesh's `MR_SUN` override and water's per-frame `MwCam.k.w` use the same codes.
    pub(super) fn mr_sun(self) -> u32 {
        match self {
            Self::March => 0,
            Self::Hardware => 1,
            Self::HardwareTerrain => 2,
            Self::HardwarePlantMarch => 3,
        }
    }
}

/// **One way the hardware sun's shade passes draw** (WARM-KEY): the sun they trace and
/// whether the mesh is multisampled (its 4x and 8x share one module; one sample has its own).
/// [`RtxPipelines`] compile the modes asked for, and others when first asked
/// ([`RtxPipelines::with_modes`]): the app draws one ([`super::super::render_core::CoreLook::hardware_sun_mode`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RtxMode {
    pub sun: MeshSun,
    pub multisampled: bool,
}

impl RtxMode {
    /// Every mode the hardware traces in: both hardware suns the trials switch between, at
    /// both sample counts ([`RtxPipelines::build`]; [`MeshSun::HardwareTerrain`] compiles on
    /// first use, [`MeshRtx::prepare`]).
    pub const ALL: [RtxMode; 4] = [
        RtxMode { sun: MeshSun::Hardware, multisampled: false },
        RtxMode { sun: MeshSun::Hardware, multisampled: true },
        RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: false },
        RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: true },
    ];

    /// Whether the hardware traces in this mode (the march needs no ray-query pipelines).
    pub fn traced(self) -> bool {
        self.sun != MeshSun::March
    }
}

/// The shade passes the mesh path draws with instead of its own (one-sample, multisampled).
pub(super) struct ShadeOverride {
    /// Each of [`LIGHTING_KINDS`], one sample and multisampled; `None` for a
    /// sample count whose passes were not compiled (WARM-KEY: that count marches).
    pub(super) pipes: [Option<[wgpu::ComputePipeline; LIGHTING_KINDS.len()]>; 2],
    pub(super) group: wgpu::BindGroup,
    /// WATER-SPEED: the water layer's shade and extra passes with its mirror rays (and sun)
    /// in hardware, one sample and multisampled (each where compiled); WATER-V2's screen
    /// water with its sun there.
    pub(super) water: [Option<WaterRtx>; 2],
    /// RF-SWITCH 4a: the sun these passes trace ([`MeshRtx::shade`] swaps them when it moves).
    pub(super) sun: MeshSun,
    /// WARM-KEY-FIX: the contents of the set these were taken from ([`RtxPipelines::serial`]):
    /// [`MeshRtx::shade`] takes them again when the set changes (a mode compiled since).
    pub(super) set: u64,
}

impl ShadeOverride {
    /// Whether a frame of `multisampled`'s sample count traces: its shade passes and its
    /// water's are here (a count not compiled marches).
    pub(super) fn traces(&self, multisampled: bool) -> bool {
        let i = usize::from(multisampled);
        self.pipes[i].is_some() && self.water[i].is_some()
    }
}

/// WARM-KEY-FIX: a fresh [`RtxPipelines::serial`].
fn next_set() -> u64 {
    static SETS: AtomicU64 = AtomicU64::new(1);
    SETS.fetch_add(1, Ordering::Relaxed)
}

/// What a build or rebuild cost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RtxBuild {
    /// Terrain group BLASes built (each made anew).
    pub blas: usize,
    pub created: usize,
    /// Nonempty terrain chunks submitted in those groups, and their triangles.
    pub terrain_chunks: usize,
    pub triangles: u64,
    /// Live TLAS instances (terrain groups and stop chunks on their reachable laps).
    pub instances: usize,
    /// TLAS slots assigned this build (including cleared slots), and allocated slots.
    pub slots_written: usize,
    pub slots_total: usize,
    /// The sun-stopping cells' geometry: chunks looked at (the remeshed ones), BLASes
    /// rebuilt (their faces changed), all chunks' triangles and stop cells, and the CPU time
    /// of meshing the looked-at chunks' faces and uploading the changed ones, ms.
    pub stop_chunks: usize,
    pub stop_blas: usize,
    pub stop_triangles: u64,
    pub stop_cells: u64,
    pub stop_ms: f64,
    /// GPU time of the BLAS and TLAS builds, ms (NaN until known: a build not waited on
    /// reports the one before's); wall time of the whole rebuild on the CPU, ms.
    pub gpu_ms: f64,
    pub wall_ms: f64,
    /// TRACED-PACE: within `wall_ms`, the CPU time of writing the TLAS slots, of recording the
    /// builds (`build_acceleration_structures`: wgpu walks every instance) and of submitting
    /// them, ms.
    pub slots_ms: f64,
    pub encode_ms: f64,
    pub submit_ms: f64,
    /// Whether anything was built (no chunk changed: nothing, not even the TLAS).
    pub built: bool,
    /// WARM-KEY: chunks in groups the first build has still to make, a budget a frame
    /// ([`MeshRtx::with_pipelines_budgeted`]); 0 once the structures are whole (the TLAS
    /// built over every chunk), which a sun may then be traced against.
    pub pending: usize,
    /// TRACED-PACE: remeshed chunks left for the next frames' syncs past [`FRAME_BLAS`] (their
    /// old structures traced meanwhile).
    pub deferred: usize,
    /// A new TLAS object was made (including the first build): cached bindings must follow.
    pub tlas_recreated: bool,
}

/// Slot ownership includes empty geometry: removals must clear the same slots as additions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TlasLayout {
    chunks: usize,
    width: u32,
    height: u32,
    depth: u32,
    laps: u32,
    laps_z: u32,
}

impl TlasLayout {
    /// The layout over `mesh`'s chunks for rays of `reach` voxels ([`Tracing::reach`]).
    fn of(mesh: &MeshCore, reach: f32) -> Self {
        Self {
            chunks: mesh.slots.len(), width: mesh.world[0], height: mesh.world[1], depth: mesh.world[2],
            laps: (reach / mesh.world[0] as f32).ceil() as u32,
            laps_z: if mesh.pipes.wrap_z { (reach / mesh.world[2] as f32).ceil() as u32 } else { 0 },
        }
    }

    fn pairs(self) -> impl Iterator<Item = (i32, i32)> {
        let (x, z) = (self.laps as i32, self.laps_z as i32);
        (-z..=z).flat_map(move |lz| (-x..=x).map(move |lx| (lx, lz)))
    }

    fn slots(self) -> usize {
        2 * self.chunks * (1 + 2 * self.laps as usize) * (1 + 2 * self.laps_z as usize)
    }

    fn writes(self, previous: Option<Self>, dirty: &[usize], all: bool) -> Vec<usize> {
        if all || previous != Some(self) { (0..self.chunks).collect() } else { dirty.to_vec() }
    }

    fn chunk_slots(self, lap: usize, chunk: usize) -> [usize; 2] {
        let terrain = lap * 2 * self.chunks + chunk;
        [terrain, terrain + self.chunks]
    }

}

/// TRACED-PACE: a TLAS of `cap` instances (its slots packed, [`SlotPack`]); 1 for the
/// placeholder made before the first TLAS write sizes the real one.
fn create_tlas(gpu: &Gpu, cap: u32) -> wgpu::Tlas {
    gpu.device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("mesh rtx chunks x laps"), max_instances: cap.max(1),
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

/// TRACED-PACE: the slots a TLAS of `need` instances is made with: room to grow by half
/// before it is made again.
fn packed_cap(need: usize) -> u32 {
    u32::try_from(need + need / 2 + 64).unwrap_or(u32::MAX)
}

/// **TRACED-PACE: the TLAS's instances packed.** wgpu walks every slot of a TLAS at each
/// build (every slot of `2 x chunks x lap pairs` on World 5 was 294,912 for 4,828
/// instances), so each key ([`TlasLayout::chunk_slots`]: a lap pair, a chunk, a geometry)
/// holding an instance owns one slot of a TLAS sized to the instances; a removal frees its
/// slot, reused first.
#[derive(Default)]
struct SlotPack {
    of: Vec<u32>,
    free: Vec<u32>,
    next: u32,
    cap: u32,
}

impl SlotPack {
    const NONE: u32 = u32::MAX;

    /// Nothing held, over `keys` keys and `cap` slots.
    fn reset(&mut self, keys: usize, cap: u32) {
        self.of.clear();
        self.of.resize(keys, Self::NONE);
        self.free.clear();
        self.next = 0;
        self.cap = cap;
    }

    /// Slots held.
    fn live(&self) -> u32 {
        self.next - self.free.len() as u32
    }

    /// The slot `key` holds, a free one given where it held none (`None`: no room).
    fn put(&mut self, key: usize) -> Option<u32> {
        if self.of[key] != Self::NONE {
            return Some(self.of[key]);
        }
        let slot = match self.free.pop() {
            Some(s) => s,
            None if self.next < self.cap => {
                self.next += 1;
                self.next - 1
            }
            None => return None,
        };
        self.of[key] = slot;
        Some(slot)
    }

    /// The slot `key` held, now free (`None`: it held none).
    fn take(&mut self, key: usize) -> Option<u32> {
        let slot = std::mem::replace(self.of.get_mut(key)?, Self::NONE);
        (slot != Self::NONE).then(|| {
            self.free.push(slot);
            slot
        })
    }
}

// A chunk keeps its own index range. The group never needs a larger index format or a
// second vertex pool. Its largest possible build is 16 * 16,384 * 2 triangles.
const GROUP_XZ: u32 = 2;
const GROUP_Y: u32 = 4;
const GROUP_CHUNKS: u32 = GROUP_XZ * GROUP_XZ * GROUP_Y;
const _: () = assert!(GROUP_CHUNKS as usize <= FRAME_BLAS);

/// The geometry actually in a BLAS. Pool moves and glyph edits leave this unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TerrainPart {
    chunk: usize,
    hash: u64,
    quads: u32,
}

#[derive(Default)]
struct TerrainGroup {
    members: Vec<usize>,
    /// Remeshed members awaiting stop-face checks. Nonempty iff queued.
    dirty: Vec<usize>,
    parts: Vec<TerrainPart>,
    blas: Option<wgpu::Blas>,
    copies: usize,
}

impl TerrainGroup {
    fn current<'a>(&'a self, slots: &'a [Slot]) -> impl Iterator<Item = TerrainPart> + 'a {
        self.members.iter().filter_map(|&chunk| {
            let slot = slots[chunk];
            (slot.quads != 0).then_some(TerrainPart { chunk, hash: slot.terrain, quads: slot.quads })
        })
    }

    fn changed(&self, slots: &[Slot]) -> bool {
        self.current(slots).ne(self.parts.iter().copied())
    }

    /// A lap needs this BLAS if any of its built geometries can be hit. While edits are
    /// deferred the live BLAS can differ from the mesh pool.
    fn reaches(&self, lap: (i32, i32), period: [u32; 2], reach: f32, at: impl Fn(usize) -> [u32; 3]) -> bool {
        self.parts.iter().any(|p| lap_reaches(at(p.chunk), lap, period, reach))
    }
}

/// Terrain groups in chunk order, with each edited group queued once, oldest first.
struct Terrain {
    groups: Vec<TerrainGroup>,
    owner: Vec<usize>,
    queue: Vec<usize>,
}

impl Terrain {
    fn new([nx, ny, nz]: [u32; 3]) -> Self {
        let (gx, gy, gz) = (nx.div_ceil(GROUP_XZ), ny.div_ceil(GROUP_Y), nz.div_ceil(GROUP_XZ));
        let mut groups: Vec<_> = (0..gx * gy * gz).map(|_| TerrainGroup::default()).collect();
        let mut owner = Vec::with_capacity((nx * ny * nz) as usize);
        // MeshCore::chunk_index runs y fastest, then x, then z. Edge groups are clipped.
        for z in 0..nz {
            for x in 0..nx {
                for y in 0..ny {
                    let g = ((z / GROUP_XZ * gx + x / GROUP_XZ) * gy + y / GROUP_Y) as usize;
                    groups[g].members.push(owner.len());
                    owner.push(g);
                }
            }
        }
        Self { groups, owner, queue: Vec::new() }
    }

    fn enqueue(&mut self, dirty: impl IntoIterator<Item = usize>) {
        for i in dirty {
            let Some(&g) = self.owner.get(i) else { continue };
            let members = &mut self.groups[g].dirty;
            if members.is_empty() {
                self.queue.push(g);
            }
            if !members.contains(&i) {
                members.push(i);
            }
        }
    }

    /// Keep a group together across both budgets. A terrain edit costs every live member,
    /// a stop-only edit just the remeshed chunks with stops. Charge any overlap once.
    fn take(&mut self, slots: &[Slot], stops: impl Fn(usize) -> bool, budget: u64, cap: usize) -> (Vec<usize>, Vec<usize>) {
        let take = blas_share(&self.queue, |g| {
            let group = &self.groups[g];
            let changed = group.changed(slots);
            group.members.iter().filter(|&&i| {
                (changed && slots[i].quads > 0) || (stops(i) && group.dirty.contains(&i))
            }).count()
        }, cap);
        let take = first_share(&self.queue[..take], |g| {
            let group = &self.groups[g];
            if group.changed(slots) { group.current(slots).map(|p| u64::from(p.quads)).sum() } else { 0 }
        }, budget);
        let mut dirty = Vec::new();
        let mut terrain = Vec::new();
        for g in self.queue.drain(..take) {
            let group = &mut self.groups[g];
            dirty.append(&mut group.dirty);
            if group.changed(slots) {
                group.parts = group.current(slots).collect();
                terrain.push(g);
            }
        }
        (dirty, terrain)
    }
}

/// One chunk's stop faces: their BLAS, the vertex buffer it was built from, and the faces.
struct Stops {
    blas: wgpu::Blas,
    vertices: wgpu::Buffer,
    positions: Vec<[f32; 3]>,
}

/// RTX-APP: the hardware sun's shade passes for one device and set of mesh pipelines
/// ([`MeshPipelines`]: the render core's), compiled ahead of need off the frame path (a cold
/// driver takes about a minute: `sink/gpu/warm.rs`). Cheap to clone (wgpu handles).
/// WARM-KEY: they hold the [`RtxMode`]s asked for ([`Self::build_for`]: the app warms the one
/// it draws), and more on demand ([`Self::with_modes`]).
#[derive(Clone)]
pub struct RtxPipelines {
    device: u64,
    mesh: MeshPipelines,
    layout: wgpu::BindGroupLayout,
    /// The shade modules, one sample and multisampled, each made when a mode first needs it.
    modules: [Option<wgpu::ShaderModule>; 2],
    shades: HashMap<RtxMode, [wgpu::ComputePipeline; LIGHTING_KINDS.len()]>,
    /// The requested water passes per sample count, shared by every sun.
    water: [Option<WaterRtx>; 2],
    /// FAR-512: the plant shade pass with its sun in hardware (`None` where it failed to
    /// compile: the plants then march, as before).
    plants: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`] (timing only),
    /// compiled with that sun's mesh passes.
    plants_terrain: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
    /// Fine, figure and live receivers use the same sample count for both mesh modes.
    plant_march_receivers: Option<FineHwSun>,
    /// WARM-KEY-FIX: which contents these are, renewed whenever a pass is added (a copy keeps
    /// it): what draws with a set ([`ShadeOverride::set`]) knows when to take it again.
    serial: u64,
}

/// The trial's WGSL: the mesh shade source with the core's `rcSun` renamed `rcSunMarch`,
/// then `mesh_rtx.wgsl`; `multisampled` as the mesh path's two shade modules.
pub fn source(multisampled: bool) -> Result<String> {
    let core = super::super::render_core::source()?;
    ensure!(core.matches("fn rcSun(").count() == 1, "rcore.wgsl: expected one `fn rcSun(`");
    let ms = format!("enable wgpu_ray_query;\n{}\n{}\n{RTX}", core.replace("fn rcSun(", "fn rcSunMarch("), super::SHADE);
    Ok(if multisampled {
        ms
    } else {
        super::one_sample(&ms)
    })
}

fn rt_layout(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let cs = wgpu::ShaderStages::COMPUTE;
    layout(gpu, "mesh rtx", &[
        entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }, cs),
        entry(1, uniform(false), cs),
    ])
}

/// WARM-KEY: what a set of hardware sun pipelines lacks for `modes`: the shade modes not
/// compiled (one pipeline per lighting kind), and the sample counts (false one
/// sample, true multisampled) missing water passes. The march needs none.
pub fn missing(have: &[RtxMode], water: [bool; 2], modes: &[RtxMode]) -> (Vec<RtxMode>, Vec<bool>) {
    let mut shades: Vec<RtxMode> = Vec::new();
    for &m in modes {
        if m.traced() && !have.contains(&m) && !shades.contains(&m) {
            shades.push(m);
        }
    }
    let water = [false, true].into_iter().filter(|&ms| !water[usize::from(ms)] && modes.iter().any(|m| m.traced() && m.multisampled == ms)).collect();
    (shades, water)
}

/// Ray-query pipelines for `shades` modes and `water` sample counts with both water looks.
/// [`RtxPipelines::compiles`] counts the actual passes, including single-look warm-ups.
pub fn pipelines_for(shades: usize, water: usize) -> usize {
    shades * LIGHTING_KINDS.len() + water * 3
}

impl RtxPipelines {
    /// Compile the hardware sun's shade passes in every mode ([`RtxMode::ALL`]: both hardware
    /// suns, one sample and multisampled) for meshes drawn with `mesh`'s pipelines: the trials'
    /// and benches'. Blocks for as long as the driver takes: call it off the frame path.
    pub fn build(gpu: &Gpu, mesh: &MeshPipelines) -> Result<Self> {
        Self::build_for(gpu, mesh, &RtxMode::ALL)
    }

    /// The requested modes, with both water looks at their sample counts.
    pub fn build_for(gpu: &Gpu, mesh: &MeshPipelines, modes: &[RtxMode]) -> Result<Self> {
        Self::build_for_water(gpu, mesh, modes, WaterPasses::Both)
    }

    /// The app warms only the water look it draws. Compile off the frame path.
    pub fn build_for_water(gpu: &Gpu, mesh: &MeshPipelines, modes: &[RtxMode], water: WaterPasses) -> Result<Self> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries");
        let layout = rt_layout(gpu);
        let mut out = Self {
            device: gpu.id(),
            mesh: mesh.clone(),
            layout,
            modules: [None, None],
            shades: HashMap::new(),
            water: [None, None],
            plants: None,
            plants_terrain: None,
            plant_march_receivers: None,
            serial: next_set(),
        };
        out.add(gpu, modes, true, water)?;
        Ok(out)
    }

    /// The first app build that owns the shared receivers can start them alongside
    /// the mesh and water. Both sides take their own ray-query turns and validate
    /// on the thread doing the compile. Neither holds a turn across the join.
    /// If no thread starts, [`Self::warm_plant_march_receivers`] finishes the
    /// work after the caller's shutdown check.
    pub fn build_plant_march(gpu: &Gpu, mesh: &MeshPipelines, multisampled: bool, water: WaterPasses) -> Result<Self> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries");
        let mode = RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled };
        std::thread::scope(|scope| {
            let job = crate::pipeline_cache::spawn_compile(scope, "cubarium-rtx-receivers", || {
                FineHwSun::compile_plant_march(gpu, &mesh.world_layout, mesh.spec, mesh.wrap_z)
            });
            let made = Self::build_for_water(gpu, mesh, &[mode], water);
            let warmed = job.ok().map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the hardware sun receivers panicked"))));
            let mut out = made?;
            out.plant_march_receivers = warmed.transpose()?;
            Ok(out)
        })
    }

    /// Compile the app's traced sun for fine models, animals and live rigs before
    /// handing this set to a frame. Tools may leave the receivers to first use.
    pub fn warm_plant_march_receivers(&mut self, gpu: &Gpu) -> Result<()> {
        ensure!(self.device == gpu.id(), "the hardware sun pipelines were built on another device");
        if self.plant_march_receivers.is_none() {
            let mesh = &self.mesh;
            let receivers = FineHwSun::compile_plant_march(gpu, &mesh.world_layout, mesh.spec, mesh.wrap_z)?;
            self.plant_march_receivers = Some(receivers);
            self.serial = next_set();
        }
        Ok(())
    }

    pub(crate) fn plant_march_receivers(&self) -> Option<&FineHwSun> {
        self.plant_march_receivers.as_ref()
    }

    /// **These and `modes` too** (WARM-KEY, compiled on demand off the frame path): a copy with
    /// the passes it lacked compiled (the same modules, layout and plants). Blocks for as long
    /// as the driver takes.
    pub fn with_modes(&self, gpu: &Gpu, modes: &[RtxMode]) -> Result<Self> {
        self.with_modes_for_water(gpu, modes, WaterPasses::Both)
    }

    /// Add only missing modes and water passes. Changing water reuses all sun passes.
    pub fn with_modes_for_water(&self, gpu: &Gpu, modes: &[RtxMode], water: WaterPasses) -> Result<Self> {
        let mut out = self.clone();
        out.add(gpu, modes, false, water)?;
        Ok(out)
    }

    /// Take into these the passes `other` (for the same device and mesh pipelines) has that
    /// these lack: two on-demand builds finishing apart keep both.
    pub fn absorb(&mut self, other: &RtxPipelines) {
        if !other.fits_pipes(self) {
            return;
        }
        let mut took = false;
        for (m, p) in &other.shades {
            if !self.shades.contains_key(m) {
                self.shades.insert(*m, p.clone());
                took = true;
            }
        }
        for i in 0..2 {
            if let Some(w) = &other.water[i] {
                took |= self.water[i].get_or_insert_default().absorb(w);
            }
            if self.modules[i].is_none() {
                self.modules[i] = other.modules[i].clone();
            }
        }
        if self.plants.is_none() && other.plants.is_some() {
            self.plants = other.plants.clone();
            took = true;
        }
        if self.plants_terrain.is_none() && other.plants_terrain.is_some() {
            self.plants_terrain = other.plants_terrain.clone();
            took = true;
        }
        if self.plant_march_receivers.is_none() && other.plant_march_receivers.is_some() {
            self.plant_march_receivers = other.plant_march_receivers.clone();
            took = true;
        }
        if took {
            self.serial = next_set();
        }
    }

    /// WARM-KEY-FIX: which contents these are: equal for copies of one set, new once a pass
    /// is added ([`Self::with_modes`], [`Self::absorb`], [`MeshRtx::prepare`]).
    pub fn serial(&self) -> u64 {
        self.serial
    }

    fn fits_pipes(&self, other: &RtxPipelines) -> bool {
        self.device == other.device && self.mesh.same(&other.mesh)
    }

    /// Whether these draw `mode` with at least one water look. See [`Self::has_for_water`]
    /// before drawing a specific look.
    pub fn has(&self, mode: RtxMode) -> bool {
        !mode.traced() || (self.shades.contains_key(&mode) && self.water[usize::from(mode.multisampled)].is_some())
    }

    /// A traced frame needs its own sample count's water as well as its mesh sun.
    pub fn has_for_water(&self, mode: RtxMode, water: WaterPasses) -> bool {
        !mode.traced() || (self.shades.contains_key(&mode)
            && WaterRtx::missing(self.water[usize::from(mode.multisampled)].as_ref(), water).is_none())
    }

    /// The modes these draw.
    pub fn modes(&self) -> Vec<RtxMode> {
        let mut m: Vec<RtxMode> = self.shades.keys().copied().filter(|m| self.has(*m)).collect();
        m.sort_by_key(|m| (m.sun as u8, m.multisampled));
        m
    }

    /// Ray-query pipelines compiled into these (the shades' and the water's, each created in a
    /// validation scope of its own: one compile thread each; plants and receivers excluded).
    pub fn compiles(&self) -> usize {
        self.shades.len() * LIGHTING_KINDS.len() + self.water.iter().flatten().map(WaterRtx::compiles).sum::<usize>()
    }

    /// Compile what these lack for `modes`, the water's and (`plants`, where not yet here) the
    /// plants' beside the shades' (a cold ray-query compile is long).
    fn add(&mut self, gpu: &Gpu, modes: &[RtxMode], plants: bool, water: WaterPasses) -> Result<()> {
        ensure!(self.device == gpu.id(), "the hardware sun pipelines were built on another device");
        let have: Vec<RtxMode> = self.shades.keys().copied().collect();
        let needs = self.water.each_ref().map(|w| WaterRtx::missing(w.as_ref(), water));
        let (todo, water_todo) = missing(&have, needs.map(|w| w.is_none()), modes);
        for ms in [false, true] {
            if todo.iter().any(|m| m.multisampled == ms) {
                self.module(gpu, ms)?;
            }
        }
        let plants = plants && self.plants.is_none();
        // STEP4-MEASURE: the timing-only terrain sun's plant shade, with its first mode.
        let terrain = todo.iter().any(|m| m.sun == MeshSun::HardwareTerrain) && self.plants_terrain.is_none();
        let (modules, mesh, layout) = (&self.modules, &self.mesh, &self.layout);
        let plant_shade = |terrain_only: bool| {
            let spec = crate::wgpu_backend::shader::Specialization(mesh.spec);
            crate::wgpu_backend::render_core::life::build_plant_hw_shade(gpu, &mesh.world_layout, spec, mesh.wrap_z, terrain_only)
        };
        let (sun, water, plants, terrain) = std::thread::scope(|s| {
            let water: Vec<_> = water_todo.iter().map(|&ms| {
                let passes = needs[usize::from(ms)].expect("missing water passes");
                (ms, s.spawn(move || mesh.compile_water_rtx(gpu, layout, ms, passes)))
            }).collect();
            let plants = plants.then(|| s.spawn(|| plant_shade(false)));
            let terrain = terrain.then(|| s.spawn(|| plant_shade(true)));
            // RF-SWITCH 4a: the app's terrain-then-plant-march sun, beside any other asked for.
            let sun = compile_shades(gpu, modules, mesh, layout, &todo);
            let water: Vec<(bool, Result<WaterRtx>)> = water
                .into_iter()
                .map(|(ms, j)| (ms, j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water's hardware compile panicked")))))
                .collect();
            let plants = plants.map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the plants' hardware compile panicked"))));
            let terrain = terrain.map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the terrain sun's plant compile panicked"))));
            (sun, water, plants, terrain)
        });
        // Renewed before any pass goes in: a set left half-filled by a failure is new too.
        if !sun.is_empty() || !water.is_empty() || matches!(plants, Some(Ok(_))) || terrain.is_some() {
            self.serial = next_set();
        }
        if let Some(t) = terrain {
            self.plants_terrain = Some(t?);
        }
        for (m, p) in sun {
            let [shade, extra, job, one, mix] = p;
            self.shades.insert(m, [shade?, extra?, job?, one?, mix?]);
        }
        for (ms, w) in water {
            let passes = w?;
            self.water[usize::from(ms)].get_or_insert_default().absorb(&passes);
        }
        match plants {
            Some(Ok(p)) => self.plants = Some(p),
            Some(Err(e)) => eprintln!("cubarium: the plants' hardware sun failed to compile, they march: {e:#}"),
            None => {}
        }
        Ok(())
    }

    /// The shade module, one sample or `multisampled`, made on first need.
    fn module(&mut self, gpu: &Gpu, multisampled: bool) -> Result<wgpu::ShaderModule> {
        let slot = &mut self.modules[usize::from(multisampled)];
        if slot.is_none() {
            *slot = Some(gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("mesh rtx shade"),
                source: wgpu::ShaderSource::Wgsl(source(multisampled)?.into()),
            }));
        }
        Ok(slot.clone().expect("made above"))
    }

    /// FAR-512: the plant shade pass with its sun in hardware, where it compiled.
    /// TRACED-PACE: whether the plants' hardware shade marches the plant bricks (compiled under
    /// the render feed's `FEED_LIFE`: no stop faces traced) rather than tracing the stop faces.
    pub(crate) fn plants_feed_life(&self) -> bool {
        self.mesh.spec[crate::wgpu_backend::shader::FEED_LIFE]
    }

    pub(crate) fn plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.plants.as_ref()
    }

    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`], once compiled.
    pub(crate) fn terrain_plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.plants_terrain.as_ref()
    }

    /// Whether these draw meshes of `mesh`'s pipelines on `gpu`: the same device, world layout
    /// and effect switches.
    pub fn fits(&self, gpu: &Gpu, mesh: &MeshPipelines) -> bool {
        self.device == gpu.id() && self.mesh.same(mesh)
    }

    /// Compile the shade passes of each of `suns` not compiled yet, one sample and
    /// multisampled, all at once: the wall time, s.
    fn compile(&mut self, gpu: &Gpu, suns: &[MeshSun]) -> Result<f64> {
        let started = Instant::now();
        let modes: Vec<RtxMode> = suns.iter().flat_map(|&sun| [false, true].map(|multisampled| RtxMode { sun, multisampled })).collect();
        self.add(gpu, &modes, false, WaterPasses::Both)?;
        Ok(started.elapsed().as_secs_f64())
    }
}

/// Each of `todo`'s lighting passes, every one on a compile thread of its own (a cold
/// ray-query compile is long; [`crate::pipeline_cache::ray_query_turn`] bounds how many run
/// at once). Error scopes are per thread, so each compile has its own: one scope serves one
/// thread's one pipeline.
fn compile_shades(
    gpu: &Gpu,
    modules: &[Option<wgpu::ShaderModule>; 2],
    mesh: &MeshPipelines,
    rt: &wgpu::BindGroupLayout,
    todo: &[RtxMode],
) -> Vec<(RtxMode, [Result<wgpu::ComputePipeline>; LIGHTING_KINDS.len()])> {
    let make = |mode: RtxMode, kind: usize| -> Result<wgpu::ComputePipeline> {
        let ms = mode.multisampled;
        let module = modules[usize::from(ms)].as_ref().context("the hardware sun's shade module was not made")?;
        let extra = super::extra_kind(kind);
        let outs = if extra { &mesh.extra_layouts[usize::from(ms)] } else { &mesh.out_layouts[usize::from(ms)] };
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh rtx shade"),
            bind_group_layouts: &[Some(&mesh.world_layout), Some(&mesh.cam_layout), Some(outs), Some(rt)],
            // RC-LOD's cap (LOD-EDGES' class switch in its w) on the extra pass.
            immediate_size: super::CAP_IMMEDIATES,
        });
        let mut c: Vec<(&str, f64)> = mesh.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        c.push(("MR_SUN", f64::from(mode.sun.mr_sun())));
        // APP-LEAK: a ray-query compile waits its turn (`pipeline_cache::ray_query_turn`).
        crate::pipeline_cache::ray_query_turn(|| {
            gpu.validated("mesh rtx shade", || {
                Ok(crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                    label: Some(if extra { "mesh rtx extra" } else { "mesh rtx shade" }),
                    layout: Some(&pl),
                    module,
                    entry_point: Some(super::SHADE_ENTRIES[kind]),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &c,
                        ..Default::default()
                    },
                    cache: gpu.disk_pipeline_cache(),
                }))
            })
        })
    };
    std::thread::scope(|scope| {
        let make = &make;
        let jobs: Vec<_> = todo.iter().map(|&m| (m, LIGHTING_KINDS.map(|kind| scope.spawn(move || make(m, kind))))).collect();
        jobs.into_iter()
            .map(|(m, p)| {
                let join = |j: std::thread::ScopedJoinHandle<'_, Result<wgpu::ComputePipeline>>| {
                    j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a hardware sun compile panicked")))
                };
                (m, p.map(join))
            })
            .collect()
    })
}

fn stop_sizes(quads: u32) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: quads * 4,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(quads * 6),
        flags: wgpu::AccelerationStructureGeometryFlags::NO_DUPLICATE_ANY_HIT_INVOCATION,
    }
}

fn quad_index(gpu: &Gpu, quads: u32) -> wgpu::Buffer {
    let index: Vec<u32> = (0..quads).flat_map(|q| [4 * q, 4 * q + 1, 4 * q + 2, 4 * q, 4 * q + 2, 4 * q + 3]).collect();
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("mesh rtx stop index"),
        size: (index.len() as u64 * 4).max(16),
        usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&index));
    buffer
}

fn blas_sizes(quads: u32) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: quads * 4,
        index_format: Some(wgpu::IndexFormat::Uint16),
        index_count: Some(quads * 6),
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    }
}

fn new_blas(gpu: &Gpu, descriptors: Vec<wgpu::BlasTriangleGeometrySizeDescriptor>) -> wgpu::Blas {
    gpu.device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: None,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors },
    )
}

pub struct MeshRtx {
    width: u32,
    side_laps: u32,
    /// WRAP-RENDER: the world's depth, and the laps in z the TLAS holds either side of the
    /// first (0 on a ring; on a torus enough for a SUN_MARCH ray, as in x).
    depth: u32,
    side_laps_z: u32,
    terrain: Terrain,
    stops: Vec<Option<Stops>>,
    stop_index: wgpu::Buffer,
    stop_index_quads: u32,
    tlas: wgpu::Tlas,
    layout: Option<TlasLayout>,
    instances: usize,
    opts: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipes: RtxPipelines,
    probe_layout: wgpu::BindGroupLayout,
    probes: HashMap<bool, wgpu::ComputePipeline>,
    probe_target: Option<((u32, u32), wgpu::Texture, wgpu::TextureView)>,
    build_timing: Timing,
    probe_timing: Timing,
    /// First-build quad budget (0 builds all at once) and layout while in progress.
    budget: u64,
    staging: Option<TlasLayout>,
    /// TRACED-PACE: what the drawn passes trace ([`Self::set_tracing`]), and a whole rewrite
    /// of the TLAS's slots owed by a change of it.
    tracing: Tracing,
    rewrite: bool,
    /// TRACED-PACE: the TLAS's packed slots, and each stop chunk's lap copies within reach (for
    /// the layout and reach of the last whole write).
    pack: SlotPack,
    copies: Vec<u32>,
}

/// WARM-KEY: how many of `pending`'s groups (in order) one frame of a budgeted first build
/// makes: groups until their terrain quads (`quads`) reach `budget`, at least one while any
/// is pending; all of them for a budget of 0.
pub fn first_share(pending: &[usize], quads: impl Fn(usize) -> u64, budget: u64) -> usize {
    if budget == 0 {
        return pending.len();
    }
    let mut sum = 0u64;
    for (n, &i) in pending.iter().enumerate() {
        sum += quads(i);
        if sum >= budget {
            return n + 1;
        }
    }
    pending.len()
}

/// WARM-KEY: the terrain quads a frame of the first hardware sun build makes (BLASes over
/// them, and the stop faces of their chunks), as the install's mesh batches go up
/// ([`super::INSTALL_QUADS`]): the sun is marched until the structures are whole.
pub const FIRST_BUILD_QUADS: u64 = super::INSTALL_QUADS;

/// TRACED-PACE: the most chunks with geometry one frame's build looks at ([`blas_share`]): each
/// may make a BLAS (a device allocation, about 35 us of the frame's CPU on the RTX 5090 with
/// its build, 2026-12-05) and mesh its stop faces. A budgeted first build's step and a frame's
/// sync both stop there; the rest wait for the next frames, the old structures (or, before the
/// first build is whole, the march) drawn meanwhile.
pub const FRAME_BLAS: usize = 64;

/// How many groups fit, in order, charging the chunks with geometry in each. Groups cost
/// at most [`GROUP_CHUNKS`] so the first always fits [`FRAME_BLAS`]. A cap of 0 takes all.
pub fn blas_share<C: Into<usize>>(chunks: &[usize], costs: impl Fn(usize) -> C, cap: usize) -> usize {
    if cap == 0 {
        return chunks.len();
    }
    let mut taken = 0usize;
    for (n, &i) in chunks.iter().enumerate() {
        taken += costs(i).into();
        if taken > cap {
            return n.max(1);
        }
    }
    chunks.len()
}

impl MeshRtx {
    /// The trial over `mesh`: its pipelines compiled here ([`RtxPipelines::build`]), and the
    /// acceleration structures built from every chunk's mesh (waited on, timed).
    pub fn new(gpu: &Gpu, mesh: &mut MeshCore) -> Result<(Self, RtxBuild)> {
        let pipes = RtxPipelines::build(gpu, &mesh.pipes)?;
        Self::with_pipelines(gpu, mesh, pipes, true)
    }

    /// The acceleration structures over every chunk of `mesh`, drawn with `pipes` (compiled
    /// ahead, [`RtxPipelines::build`]); `wait` for the build to finish (a measurement) or not
    /// (the frame path: queue order puts it before the frame that reads it). From now on
    /// `mesh` notes the chunks it remeshes for [`Self::sync`].
    pub fn with_pipelines(gpu: &Gpu, mesh: &mut MeshCore, pipes: RtxPipelines, wait: bool) -> Result<(Self, RtxBuild)> {
        Self::make(gpu, mesh, pipes, 0, wait, Tracing::ALL)
    }

    /// **The acceleration structures over `mesh` made over frames** (WARM-KEY, the frame
    /// path): this call and each [`Self::sync_frame`] after it make groups until their terrain
    /// quads reach `quads` ([`first_share`]; remeshed chunks join the queue), none
    /// waited on, and the TLAS over all of them with the last. Until then the structures are
    /// not [`Self::complete`] and no sun may be traced against them ([`Self::shade`] gives the
    /// march). `quads` 0 makes them all now, as [`Self::with_pipelines`]. TRACED-PACE: made for
    /// `tracing` (the stop faces only where a pass traces them, lap copies only within reach).
    pub fn with_pipelines_budgeted(gpu: &Gpu, mesh: &mut MeshCore, pipes: RtxPipelines, quads: u64, tracing: Tracing) -> Result<(Self, RtxBuild)> {
        Self::make(gpu, mesh, pipes, quads, false, tracing)
    }

    /// **TRACED-PACE: what the drawn passes trace from now on.** Stop faces no pass traces are
    /// dropped (and not meshed again until one does: then every chunk's are made at the next
    /// sync); a new reach places the lap copies again. Either rewrites the TLAS once at the next
    /// sync; the same `tracing` again costs nothing.
    pub fn set_tracing(&mut self, mesh: &mut MeshCore, tracing: Tracing) {
        if tracing == self.tracing {
            return;
        }
        if tracing.stops && !self.tracing.stops {
            mesh.rt_dirty.extend(0..mesh.slots.len());
        }
        if !tracing.stops {
            self.stops.iter_mut().for_each(|s| *s = None);
        }
        self.tracing = tracing;
        self.rewrite = true;
    }

    /// TRACED-PACE: what the structures are made for ([`Self::set_tracing`]).
    pub fn tracing(&self) -> Tracing {
        self.tracing
    }

    /// Whether the structures are whole: the TLAS built over all the groups and stops.
    pub fn complete(&self) -> bool {
        self.layout.is_some()
    }

    /// Draw with `pipes` from now on (the same device and mesh pipelines: a set with more
    /// modes compiled since, WARM-KEY). The shade passes in use are taken again from them on
    /// the next [`Self::shade`] (WARM-KEY-FIX), and the structures' group is made again for
    /// their layout where it is another (a set compiled apart).
    pub fn set_pipelines(&mut self, gpu: &Gpu, pipes: RtxPipelines) -> Result<()> {
        ensure!(pipes.fits_pipes(&self.pipes), "these hardware sun pipelines were built for another device or mesh pipelines");
        let relayout = pipes.layout != self.pipes.layout;
        self.pipes = pipes;
        if relayout && self.complete() {
            self.group = group(gpu, "mesh rtx", &self.pipes.layout, &[(0, self.tlas.as_binding()), (1, self.opts.as_entire_binding())]);
        }
        Ok(())
    }

    fn make(gpu: &Gpu, mesh: &mut MeshCore, pipes: RtxPipelines, budget: u64, wait: bool, tracing: Tracing) -> Result<(Self, RtxBuild)> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries (Gpu::ray_queries)");
        ensure!(pipes.fits(gpu, &mesh.pipes), "these hardware sun pipelines were built for another device or mesh pipelines");
        ensure!(
            mesh.positions.usage().contains(wgpu::BufferUsages::BLAS_INPUT),
            "the mesh pool was made without BLAS_INPUT"
        );
        let width = mesh.world[0];
        let side_laps = (tracing.reach / width as f32).ceil() as u32;
        let depth = mesh.world[2];
        let side_laps_z = if mesh.pipes.wrap_z { (tracing.reach / depth as f32).ceil() as u32 } else { 0 };
        let n = mesh.slots.len();
        ensure!(n < 1 << 24, "the chunk index rides in 24 bits of instance data");
        let limits = gpu.device.limits();
        ensure!(limits.max_blas_geometry_count >= GROUP_CHUNKS &&
            limits.max_blas_primitive_count >= GROUP_CHUNKS * super::MAX_QUADS * 2,
            "the device cannot fit a terrain group in one BLAS");
        let tlas = create_tlas(gpu, 1);
        let opts = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh rtx opts"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut rtx = Self {
            width,
            side_laps,
            depth,
            side_laps_z,
            terrain: Terrain::new(mesh.solid.chunk_dims()),
            stops: (0..n).map(|_| None).collect(),
            stop_index: quad_index(gpu, 1024),
            stop_index_quads: 1024,
            tlas,
            layout: None,
            instances: 0,
            opts,
            // Placeholder until the TLAS build has been submitted.
            group: group(gpu, "mesh rtx placeholder", &layout(gpu, "empty", &[]), &[]),
            probe_layout: layout_probe(gpu),
            pipes,
            probes: HashMap::new(),
            probe_target: None,
            build_timing: Timing::default(),
            probe_timing: Timing::default(),
            budget,
            staging: Some(TlasLayout::of(mesh, tracing.reach)),
            tracing,
            rewrite: false,
            pack: SlotPack::default(),
            copies: Vec::new(),
        };
        mesh.rt_track = true;
        mesh.rt_dirty = (0..n).collect();
        rtx.write_opts(gpu, 0, 8.0, 0, REACH);
        let built = rtx.build(gpu, mesh, wait, true)?;
        Ok((rtx, built))
    }

    /// FAR-512: the structures the sun is traced against (the plant shade binds them too).
    pub(crate) fn tlas(&self) -> &wgpu::Tlas {
        &self.tlas
    }

    /// Stop tracking `mesh`: its shade passes back to the march, its remeshes no longer noted.
    pub fn detach(mesh: &mut MeshCore) {
        mesh.rt_track = false;
        mesh.rt_dirty.clear();
        mesh.rt_shade = None;
    }

    fn write_opts(&self, gpu: &Gpu, ao_rays: u32, ao_len: f32, refl_rays: u32, refl_len: f32) {
        let mut bytes = Vec::with_capacity(32);
        for x in [self.width as f32, self.side_laps as f32, ao_len, refl_len] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
        for x in [ao_rays, refl_rays, 0, 0] {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.opts, 0, &bytes);
    }

    /// Rebuild every terrain and stop BLAS, and the TLAS (waited on).
    pub fn rebuild_all(&mut self, gpu: &Gpu, mesh: &mut MeshCore) -> Result<RtxBuild> {
        self.terrain = Terrain::new(mesh.solid.chunk_dims());
        self.stops.iter_mut().for_each(|s| *s = None);
        mesh.rt_dirty = (0..mesh.slots.len()).collect();
        self.build(gpu, mesh, true, true)
    }

    /// Bring the acceleration structures up to the chunks `mesh` remeshed since the last
    /// sync: groups whose terrain changed get a new terrain BLAS, chunks whose stop faces
    /// changed a new stop BLAS, and the TLAS is rebuilt when either did (a dig's cost, or a
    /// sim tick's). Waited on and timed.
    pub fn sync(&mut self, gpu: &Gpu, mesh: &mut MeshCore) -> Result<RtxBuild> {
        self.build(gpu, mesh, true, false)
    }

    /// [`Self::sync`] on the frame path: nothing waited on (the frame's submission follows
    /// the build's), the GPU time the last timed build's.
    pub fn sync_frame(&mut self, gpu: &Gpu, mesh: &mut MeshCore) -> Result<RtxBuild> {
        self.build(gpu, mesh, false, false)
    }

    fn build(&mut self, gpu: &Gpu, mesh: &mut MeshCore, wait: bool, all: bool) -> Result<RtxBuild> {
        let started = Instant::now();
        let layout = TlasLayout::of(mesh, self.tracing.reach);
        let prior = self.layout.or(self.staging);
        if prior != Some(layout) {
            // A larger ray reach only changes lap copies. A new world stride invalidates
            // the queued groups too, so march until the new structures are complete.
            if prior.is_some_and(|p| (p.width, p.height, p.depth, p.chunks) != (layout.width, layout.height, layout.depth, layout.chunks)) {
                ensure!(layout.chunks < 1 << 24, "the chunk index rides in 24 bits of instance data");
                self.layout = None;
                mesh.rt_shade = None;
                self.instances = 0;
                self.terrain = Terrain::new(mesh.solid.chunk_dims());
                self.stops = (0..layout.chunks).map(|_| None).collect();
                mesh.rt_dirty = (0..layout.chunks).collect();
            }
            self.width = layout.width;
            self.depth = layout.depth;
            self.side_laps = layout.laps;
            self.side_laps_z = layout.laps_z;
            self.write_opts(gpu, 0, 8.0, 0, REACH);
        }

        let first = !self.complete();
        // A waited sync finishes all work, as does an explicitly unbudgeted first build.
        let cap = if wait || (first && self.budget == 0) { 0 } else { FRAME_BLAS };
        let budget = if first && !wait { self.budget } else { 0 };
        if self.terrain.queue.is_empty() {
            mesh.rt_dirty.sort_unstable();
        }
        self.terrain.enqueue(mesh.rt_dirty.drain(..));
        let (dirty, terrain) = self.terrain.take(&mesh.slots, |i| self.tracing.stops && !mesh.cells[i].1.is_empty(), budget, cap);
        let tlas = !first || self.terrain.queue.is_empty();
        let all = tlas && (all || self.layout != Some(layout) || self.rewrite);
        let mut out = self.build_set(gpu, mesh, layout, dirty, terrain, all, wait, tlas, started)?;
        if tlas {
            self.staging = None;
            self.rewrite = false;
            out.deferred = self.terrain.queue.iter().map(|&g| self.terrain.groups[g].dirty.len()).sum();
        } else {
            self.staging = Some(layout);
            out.pending = self.terrain.queue.iter().map(|&g| self.terrain.groups[g].members.len()).sum();
        }
        if first {
            gpu.check_alive()?;
        }
        Ok(out)
    }

    /// Check the remeshed chunks' stops and build changed terrain groups. With `tlas`,
    /// write the slots and build the TLAS (`all`: every slot written).
    #[allow(clippy::too_many_arguments)]
    fn build_set(&mut self, gpu: &Gpu, mesh: &mut MeshCore, layout: TlasLayout, dirty: Vec<usize>, terrain: Vec<usize>, all: bool, wait: bool, tlas: bool, started: Instant) -> Result<RtxBuild> {
        let mut out = RtxBuild { stop_chunks: dirty.len(), gpu_ms: f64::NAN, instances: self.instances,
            slots_total: self.pack.cap as usize, ..Default::default() };
        if dirty.is_empty() && !all {
            return Ok(out);
        }
        let mut stop_dirty = Vec::new();
        // The stop faces of the remeshed chunks, from the CPU-side classes, over the threads.
        let t = Instant::now();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let faces: Vec<Vec<[f32; 3]>> = if !self.tracing.stops {
            // TRACED-PACE: no pass traces them: none meshed, none built.
            vec![Vec::new(); dirty.len()]
        } else {
            let m: &MeshCore = mesh;
            let one = |i: usize| mesher::stop_faces(&m.solid, m.chunk_at(i), &m.cells[i].1);
            let with_stops = dirty.iter().filter(|&&i| !m.cells[i].1.is_empty()).count();
            if with_stops < 8 || threads == 1 {
                dirty.iter().map(|&i| one(i)).collect()
            } else {
                let per = dirty.len().div_ceil(threads).max(1);
                std::thread::scope(|s| {
                    let jobs: Vec<_> = dirty.chunks(per).map(|part| s.spawn(move || part.iter().map(|&i| one(i)).collect::<Vec<_>>())).collect();
                    jobs.into_iter().flat_map(|j| j.join().expect("stop face thread")).collect()
                })
            }
        };
        let mut stop_built = Vec::new();
        for (&i, f) in dirty.iter().zip(faces) {
            let same = self.stops[i].as_ref().map_or(f.is_empty(), |s| s.positions == f);
            if same {
                continue;
            }
            stop_dirty.push(i);
            if f.is_empty() {
                self.stops[i] = None;
                continue;
            }
            let quads = f.len() as u32 / 4;
            if quads > self.stop_index_quads {
                self.stop_index_quads = quads.next_power_of_two();
                self.stop_index = quad_index(gpu, self.stop_index_quads);
            }
            let vertices = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("mesh rtx stop faces"),
                size: f.len() as u64 * 12,
                usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&f));
            self.stops[i] = Some(Stops { blas: new_blas(gpu, vec![stop_sizes(quads)]), vertices, positions: f });
            stop_built.push((i, quads));
        }
        out.stop_blas = stop_built.len();
        out.stop_triangles = self.stops.iter().flatten().map(|s| s.positions.len() as u64 / 2).sum();
        out.stop_cells = mesh.cells.iter().map(|c| c.1.len() as u64).sum();
        out.stop_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut built = Vec::new();
        for &g in &terrain {
            let group = &mut self.terrain.groups[g];
            if group.parts.is_empty() {
                group.blas = None;
                continue;
            }
            let sizes: Vec<_> = group.parts.iter().map(|p| blas_sizes(p.quads)).collect();
            group.blas = Some(new_blas(gpu, sizes.clone()));
            out.terrain_chunks += group.parts.len();
            out.triangles += group.parts.iter().map(|p| u64::from(p.quads) * 2).sum::<u64>();
            built.push((g, sizes));
        }
        out.blas = built.len();
        out.created = built.len();
        if !all && terrain.is_empty() && stop_dirty.is_empty() {
            out.wall_ms = started.elapsed().as_secs_f64() * 1e3;
            return Ok(out);
        }
        out.built = true;
        let slots_at = Instant::now();
        let mut recreated = false;
        if tlas {
            let (period, reach) = ([layout.width, layout.depth], self.tracing.reach);
            let m: &MeshCore = mesh;
            if !self.tracing.stops {
                self.copies.clear();
            } else if all || self.copies.len() != layout.chunks {
                self.copies = (0..layout.chunks).map(|i| layout.pairs().filter(|&p| lap_reaches(m.chunk_at(i), p, period, reach)).count() as u32).collect();
            }
            // Count and write from the same built members. A single member can add or
            // remove the last reachable face of a group on a side lap.
            let groups = &mut self.terrain.groups;
            let mut terrain = terrain;
            if all {
                terrain = (0..groups.len()).collect();
            }
            for &g in &terrain {
                groups[g].copies = layout.pairs()
                    .filter(|&p| groups[g].reaches(p, period, reach, |i| m.chunk_at(i))).count();
            }
            let need = groups.iter().map(|g| g.copies).sum::<usize>() +
                self.stops.iter().zip(&self.copies).filter(|(s, _)| s.is_some()).map(|(_, &n)| n as usize).sum::<usize>();
            let limit = gpu.device.limits().max_tlas_instance_count;
            ensure!(need <= limit as usize, "the terrain and stops need {need} TLAS instances, over the device limit {limit}");
            // A whole write (the first, a new layout or tracing, or no room left): every key
            // packed afresh, into a TLAS made anew where it is too small or far too big.
            let whole = all || need > self.pack.cap as usize;
            if whole {
                let cap = packed_cap(need).min(limit);
                if self.pack.cap == 0 || need > self.pack.cap as usize || self.pack.cap > cap.saturating_mul(4) {
                    self.tlas = create_tlas(gpu, cap);
                    recreated = true;
                } else {
                    for slot in 0..self.pack.cap as usize {
                        self.tlas[slot] = None;
                    }
                }
                let cap = if recreated { cap } else { self.pack.cap };
                self.pack.reset(layout.slots(), cap);
            }
            let stop_writes = if self.tracing.stops { layout.writes(self.layout, &stop_dirty, whole) } else { Vec::new() };
            if whole && !all {
                terrain = (0..groups.len()).collect();
            }
            // Terrain keys use the dense group index. Stops keep the per-chunk keys.
            // Free old slots before assigning any new one.
            let mut sets = Vec::new();
            for (lap_i, (lap, lap_z)) in layout.pairs().enumerate() {
                let t = [1.0, 0.0, 0.0, lap as f32 * self.width as f32, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, lap_z as f32 * self.depth as f32];
                let mut write = |key, instance| {
                    if let Some(instance) = instance {
                        sets.push((key, instance));
                    } else if let Some(slot) = self.pack.take(key) {
                        self.tlas[slot as usize] = None;
                        out.slots_written += 1;
                    }
                };
                for &g in &terrain {
                    let group = &groups[g];
                    let instance = group.blas.as_ref()
                        .filter(|_| group.reaches((lap, lap_z), period, reach, |i| m.chunk_at(i)))
                        .map(|b| wgpu::TlasInstance::new(b, t, g as u32, 0x01));
                    write(layout.chunk_slots(lap_i, g)[0], instance);
                }
                for &i in &stop_writes {
                    let instance = self.stops[i].as_ref()
                        .filter(|_| lap_reaches(m.chunk_at(i), (lap, lap_z), period, reach))
                        .map(|s| wgpu::TlasInstance::new(&s.blas, t, i as u32, 0x02));
                    write(layout.chunk_slots(lap_i, i)[1], instance);
                }
            }
            for (key, instance) in sets {
                let slot = self.pack.put(key).context("TLAS slot: the packed TLAS has no room")?;
                self.tlas[slot as usize] = Some(instance);
                out.slots_written += 1;
            }
            debug_assert_eq!(self.pack.live() as usize, need, "the packed slots hold every instance once");
            self.layout = Some(layout);
            self.instances = need;
            out.slots_total = self.pack.cap as usize;
        }
        out.tlas_recreated = recreated;
        out.instances = self.instances;
        out.slots_ms = slots_at.elapsed().as_secs_f64() * 1e3;
        let encode_at = Instant::now();
        let mut entries: Vec<_> = built.iter().map(|(g, sizes)| {
            let group = &self.terrain.groups[*g];
            let geometries = group.parts.iter().zip(sizes).map(|(part, size)| wgpu::BlasTriangleGeometry {
                size,
                vertex_buffer: &mesh.positions,
                first_vertex: mesh.slots[part.chunk].base,
                vertex_stride: 12,
                index_buffer: Some(&mesh.quad_index),
                first_index: Some(0),
                transform_buffer: None,
                transform_buffer_offset: None,
            }).collect();
            wgpu::BlasBuildEntry {
                blas: group.blas.as_ref().unwrap(),
                geometry: wgpu::BlasGeometries::TriangleGeometries(geometries),
            }
        }).collect();
        let stop_sizes: Vec<_> = stop_built.iter().map(|&(_, q)| stop_sizes(q)).collect();
        entries.extend(stop_built.iter().zip(&stop_sizes).map(|(&(i, _), size)| {
            let s = self.stops[i].as_ref().unwrap();
            wgpu::BlasBuildEntry {
                blas: &s.blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: &s.vertices,
                    first_vertex: 0,
                    vertex_stride: 12,
                    index_buffer: Some(&self.stop_index),
                    first_index: Some(0),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            }
        }));
        // Submit independently: dropping a later frame encoder must never lose these builds.
        let mut encoder = gpu.encoder("mesh rtx build");
        // The last build's stamps are read now (one behind on the frame path).
        if !wait {
            self.build_timing.retire();
        }
        let timing = self.build_timing.begin(gpu, 2);
        if let Some(t) = &timing {
            t.stamp(&mut encoder, 0);
        }
        // WARM-KEY: a first build's earlier frames make BLASes alone; the TLAS over them all
        // comes with the last.
        let tlases: &[&wgpu::Tlas] = if tlas { &[&self.tlas] } else { &[] };
        encoder.build_acceleration_structures(entries.iter(), tlases.iter().copied());
        if let Some(t) = timing {
            t.stamp(&mut encoder, 1);
            self.build_timing.finish(&mut encoder, t);
        }
        let finished = encoder.finish();
        out.encode_ms = encode_at.elapsed().as_secs_f64() * 1e3;
        let submit_at = Instant::now();
        let submission = gpu.queue.submit([finished]);
        out.submit_ms = submit_at.elapsed().as_secs_f64() * 1e3;
        if wait {
            gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
            self.build_timing.retire();
            gpu.check_alive()?;
        }
        if recreated {
            // TRACED-PACE: a TLAS made anew (a new layout, the first, or one grown): the
            // structures' group follows it.
            self.group = group(gpu, "mesh rtx", &self.pipes.layout, &[(0, self.tlas.as_binding()), (1, self.opts.as_entire_binding())]);
            if let Some(shade) = mesh.rt_shade.as_mut() {
                shade.group = self.group.clone();
            }
        }
        out.gpu_ms = self.build_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        out.wall_ms = started.elapsed().as_secs_f64() * 1e3;
        Ok(out)
    }

    /// Compile the shade passes for each of `suns` not yet compiled, all at once (a cold
    /// ray-query pipeline takes the driver a minute or more): the wall time, s.
    pub fn prepare(&mut self, gpu: &Gpu, suns: &[MeshSun]) -> Result<f64> {
        self.pipes.compile(gpu, suns)
    }

    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`] these structures were
    /// prepared with ([`Self::prepare`]), if any.
    pub(crate) fn terrain_plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.pipes.terrain_plant_shade()
    }

    /// The shade passes `sun` draws with, compiled ([`Self::prepare`]); `None` for the march.
    pub(super) fn shade_override(&self, sun: MeshSun) -> Option<ShadeOverride> {
        let pipes = [false, true].map(|multisampled| self.pipes.shades.get(&RtxMode { sun, multisampled }).cloned());
        if pipes.iter().all(Option::is_none) {
            return None;
        }
        Some(ShadeOverride { pipes, group: self.group.clone(), water: self.pipes.water.clone(), sun, set: self.pipes.serial })
    }

    /// Draw `mesh`'s frames with `mode`'s sun's shade passes, compiled ([`Self::prepare`]),
    /// unless it already draws with that sun's from these pipelines as they are now (the frame
    /// path's, each frame; WARM-KEY-FIX: a set handed in or grown since is taken again).
    /// Whether a frame of `mode` traces: its sample count's shade and water passes are here.
    pub fn shade(&self, mesh: &mut MeshCore, mode: RtxMode) -> bool {
        if mesh.rt_shade.as_ref().is_none_or(|s| s.sun != mode.sun || s.set != self.pipes.serial) {
            mesh.rt_shade = self.shade_override(mode.sun);
        }
        mesh.rt_shade.as_ref().is_some_and(|s| s.traces(mode.multisampled))
    }

    /// Draw `mesh`'s frames with `sun`'s shade passes (with shadows on), compiling them first
    /// if need be.
    pub fn set_sun(&mut self, gpu: &Gpu, mesh: &mut MeshCore, sun: MeshSun) -> Result<()> {
        if sun == MeshSun::March {
            mesh.rt_shade = None;
            return Ok(());
        }
        self.prepare(gpu, &[sun])?;
        mesh.rt_shade = self.shade_override(sun);
        Ok(())
    }

    /// The probe over the surface the mesh path's last frame met: `ao_rays` AO rays of
    /// `ao_len` voxels and `refl_rays` (0 or 1) reflection rays of [`REACH`] a pixel, by the
    /// march or the hardware. Its GPU time, ms, and the output's mean (a check both ways agree).
    #[allow(clippy::too_many_arguments)]
    pub fn probe(&mut self, gpu: &Gpu, mesh: &MeshCore, renderer: &VoxelRenderer, hardware: bool, ao_rays: u32, ao_len: f32, refl_rays: u32) -> Result<(f64, f64)> {
        let t = mesh.targets.as_ref().context("nothing drawn yet")?;
        let size = t.size;
        let (world_layout, world) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        if self.probe_target.as_ref().is_none_or(|(s, _, _)| *s != size) {
            let tex = gpu.texture(
                "mesh rtx probe",
                wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                wgpu::TextureDimension::D2,
                wgpu::TextureFormat::R32Float,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let view = tex.create_view(&Default::default());
            self.probe_target = Some((size, tex, view));
        }
        // A group a call: the mesh path makes its targets anew when the samples change.
        let g = group(gpu, "mesh rtx probe", &self.probe_layout, &[
            (12, wgpu::BindingResource::TextureView(&t.surface.view)),
            (13, wgpu::BindingResource::TextureView(&self.probe_target.as_ref().unwrap().2)),
        ]);
        if !self.probes.contains_key(&hardware) {
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh rtx probe"),
                bind_group_layouts: &[Some(world_layout), Some(&mesh.pipes.cam_layout), Some(&self.probe_layout), Some(&self.pipes.layout)],
                immediate_size: 0,
            });
            let module = self.pipes.module(gpu, false)?;
            let mut c: Vec<(&str, f64)> = self.pipes.mesh.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("MR_PROBE", f64::from(u8::from(hardware))));
            let p = crate::pipeline_cache::ray_query_turn(|| {
                crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                    label: Some("mesh rtx probe"),
                    layout: Some(&pl),
                    module: &module,
                    entry_point: Some("mrProbe"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &c,
                        ..Default::default()
                    },
                    cache: None,
                })
            });
            self.probes.insert(hardware, p);
        }
        self.write_opts(gpu, ao_rays, ao_len, refl_rays, REACH);
        let tex = &self.probe_target.as_ref().unwrap().1;
        let mut encoder = gpu.encoder("mesh rtx probe");
        let timing = self.probe_timing.begin(gpu, 2);
        if let Some(f) = &timing {
            f.stamp(&mut encoder, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("mesh rtx probe"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.probes[&hardware]);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &mesh.cam_group, &[]);
            pass.set_bind_group(2, &g, &[]);
            pass.set_bind_group(3, &self.group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        if let Some(f) = timing {
            f.stamp(&mut encoder, 1);
            self.probe_timing.finish(&mut encoder, f);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
        self.probe_timing.retire();
        gpu.check_alive()?;
        let ms = self.probe_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        let values = read_r32f(gpu, tex)?;
        let mean = values.iter().map(|&v| f64::from(v)).sum::<f64>() / values.len().max(1) as f64;
        Ok((ms, mean))
    }

    /// Ring laps the TLAS holds either side of the first.
    pub fn side_laps(&self) -> u32 {
        self.side_laps
    }
}

fn layout_probe(gpu: &Gpu) -> wgpu::BindGroupLayout {
    let cs = wgpu::ShaderStages::COMPUTE;
    layout(gpu, "mesh rtx probe", &[
        entry(12, wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        }, cs),
        entry(13, wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: wgpu::TextureFormat::R32Float,
            view_dimension: wgpu::TextureViewDimension::D2,
        }, cs),
    ])
}

fn read_r32f(gpu: &Gpu, tex: &wgpu::Texture) -> Result<Vec<f32>> {
    let (w, h) = (tex.width(), tex.height());
    let row = (u64::from(w) * 4).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("mesh rtx probe readback"),
        size: row * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("mesh rtx probe readback");
    encoder.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: Some(h) },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    super::wait(gpu, submission)?;
    let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("probe readback: {e:?}"))?;
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let at = y * row as usize + 4 * x;
            out.push(f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
        }
    }
    drop(bytes);
    buffer.unmap();
    Ok(out)
}

// TLAS-DIRTY: kept slots against a full rewrite over edit sequences (independent pass).
#[cfg(test)]
#[path = "tlas_slots_indep_tests.rs"]
mod tlas_slots_indep_tests;

#[cfg(test)]
mod tests {
    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    /// WARM-KEY: **a budgeted first build takes chunks until their quads reach the budget**,
    /// at least one a frame (a chunk bigger than the budget is still made), and every chunk
    /// over the frames; a budget of 0 takes all at once. Hand-worked: quads 100, 50, 300, 0, 10
    /// at a budget of 150 make chunks {0, 1} (150), then {2} (300 alone), then {3, 4} (the rest).
    #[test]
    fn first_share_takes_a_budget_of_quads_a_frame_and_at_least_one_chunk() {
        use super::first_share;
        let quads = [100u64, 50, 300, 0, 10];
        let q = |i: usize| quads[i];
        let mut pending: Vec<usize> = (0..5).collect();
        let mut frames = Vec::new();
        while !pending.is_empty() {
            let n = first_share(&pending, q, 150);
            assert!(n >= 1, "a frame made no chunk");
            frames.push(pending.drain(..n).collect::<Vec<_>>());
        }
        assert_eq!(frames, vec![vec![0, 1], vec![2], vec![3, 4]]);
        assert_eq!(first_share(&[0, 1, 2, 3, 4], q, 0), 5, "no budget: all at once");
        assert_eq!(first_share(&[], q, 150), 0);
        assert_eq!(first_share(&[2, 0], q, 1), 1, "a chunk over the budget alone");
    }

    #[test]
    fn terrain_groups_charge_all_members_and_finish_old_work_before_new_edits() {
        use super::{Slot, Terrain};
        // Two full groups and one half-width edge. Chunk order is y, x, z.
        let mut terrain = Terrain::new([5, 4, 2]);
        let mut slots = vec![Slot { quads: 1, ..Slot::default() }; 40];
        terrain.enqueue(0..40);
        assert_eq!(terrain.take(&slots, |_| false, 1, 32).1, [0], "one group crosses the first-build budget");
        assert_eq!(terrain.groups[0].parts.len(), 16);
        slots[0].terrain = 1;
        terrain.enqueue([0, 0, 1]);
        assert_eq!(terrain.take(&slots, |_| false, 0, 20).1, [1], "16 + 8 won't fit");
        slots[0].terrain = 2;
        terrain.enqueue([0]);
        assert_eq!(terrain.take(&slots, |_| false, 0, 20).1, [2], "8 + 16 won't fit, even with just one dig");
        assert_eq!(terrain.groups[2].parts.len(), 8);
        assert_eq!(terrain.take(&slots, |_| false, 0, 20), (vec![0, 1], vec![0]));
        assert_eq!(terrain.groups[0].parts[0].hash, 2, "the queued group took the latest edit");
        slots[0].base += 16;
        slots[1].glyphs += 1;
        terrain.enqueue([0, 1]);
        assert!(terrain.take(&slots, |_| false, 0, 20).1.is_empty(), "moves and glyphs leave terrain alone");
        assert!(terrain.queue.is_empty());
    }

    #[test]
    fn terrain_laps_are_the_union_of_actual_member_copies() {
        use super::{Slot, Terrain};
        // Columns 8 and 9 share a group. Only column 8 reaches the east lap at 128.
        // Likewise for z. Neither off-diagonal chunk can reach the corner on its own.
        let mut terrain = Terrain::new([32, 1, 32]);
        let mut slots = vec![Slot::default(); 32 * 32];
        let a = 8 * 32 + 8;
        let g = terrain.owner[a];
        let reaches = |t: &Terrain, lap, r| t.groups[g].reaches(lap, [512, 512], r, |i| [(i % 32) as u32, 0, (i / 32) as u32]);
        slots[a + 1].quads = 1;
        slots[a + 32].quads = 1;
        terrain.enqueue([a + 1, a + 32]);
        assert_eq!(terrain.take(&slots, |_| false, 0, 0).1, [g]);
        assert!(reaches(&terrain, (1, 0), 128.0) && reaches(&terrain, (0, 1), 128.0));
        assert!(!reaches(&terrain, (1, 1), 128.0));
        assert!(reaches(&terrain, (1, 1), 200.0), "long water ray");
        slots[a].quads = 1;
        terrain.enqueue([a]);
        assert!(!reaches(&terrain, (1, 1), 128.0), "queued edits leave the old copies intact");
        assert_eq!(terrain.take(&slots, |_| false, 0, 0).1, [g]);
        assert!(reaches(&terrain, (1, 1), 128.0));
        slots.fill(Slot::default());
        terrain.enqueue([a, a + 1, a + 32]);
        assert_eq!(terrain.take(&slots, |_| false, 0, 0).1, [g]);
        assert!(!reaches(&terrain, (0, 0), 128.0), "an emptied group holds no instance");
    }

    #[test]
    fn mesh_and_water_share_the_shader_sun_codes() {
        use super::MeshSun;
        assert_eq!(MeshSun::Hardware.mr_sun(), 1, "trace stop faces");
        assert_eq!(MeshSun::HardwareTerrain.mr_sun(), 2, "skip plant casters");
        assert_eq!(MeshSun::HardwarePlantMarch.mr_sun(), 3, "march plant bricks");
    }

    /// WARM-KEY: **a set compiles only the modes asked for and their sample counts' water**:
    /// The mesh plan is shared. Each new traced mode adds lighting passes and
    /// only the first mode at each sample count needs water passes.
    #[test]
    fn missing_counts_only_the_asked_modes_and_their_waters() {
        use super::{MeshSun, RtxMode, missing, pipelines_for};
        let app = RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: true };
        let (shades, water) = missing(&[], [false, false], &[app]);
        assert_eq!((shades.clone(), water.clone()), (vec![app], vec![true]));
        let entries = super::LIGHTING_KINDS.map(|kind| super::super::SHADE_ENTRIES[kind]);
        assert_eq!(entries, ["shade", "extra", "extraJob", "shadeOne", "shadeMix"]);
        let kinds = entries.len();
        assert_eq!(pipelines_for(shades.len(), water.len()), kinds + 3);
        let (all, all_water) = missing(&[], [false, false], &RtxMode::ALL);
        assert_eq!(pipelines_for(all.len(), all_water.len()), 4 * kinds + 2 * 3, "every mode: both suns, both sample counts");
        assert_eq!(missing(&[app], [false, true], &[app]), (vec![], vec![]), "already here");
        let march = RtxMode { sun: MeshSun::March, multisampled: true };
        assert_eq!(missing(&[], [false, false], &[march]), (vec![], vec![]), "the march traces nothing");
        let full = RtxMode { sun: MeshSun::Hardware, multisampled: true };
        assert_eq!(missing(&[app], [false, true], &[full]), (vec![full], vec![]), "the same count's water is here");
        let one = RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: false };
        assert_eq!(missing(&[app], [false, true], &[one, one]), (vec![one], vec![false]), "one sample: its own shades and water, once");
    }

    #[test]
    fn tlas_slot_writes_cover_dirty_chunks_and_layout_changes() {
        use super::TlasLayout;
        use std::collections::BTreeSet;
        for laps_z in [0, 1, 2] {
            let layout = TlasLayout { chunks: 7, width: 64, height: 32, depth: 96, laps: 2, laps_z };
            let dirty = [1, 5];
            let slots = |previous, all| {
                let chunks = layout.writes(previous, &dirty, all);
                layout.pairs().enumerate().flat_map(|(lap, _)| {
                    chunks.iter().flat_map(move |&chunk| layout.chunk_slots(lap, chunk))
                }).collect::<BTreeSet<_>>()
            };
            // Independent ownership oracle: each lap contains terrain then stop chunks.
            let expected: BTreeSet<_> = (0..layout.slots()).filter(|slot| dirty.contains(&(slot % layout.chunks))).collect();
            assert_eq!(slots(Some(layout), false), expected);
            let full: BTreeSet<_> = (0..layout.slots()).collect();
            assert_eq!(slots(None, false), full);
            assert_eq!(slots(Some(layout), true), full);
            for previous in [
                TlasLayout { chunks: 8, ..layout }, TlasLayout { laps: 3, ..layout },
                TlasLayout { laps_z: laps_z + 1, ..layout }, TlasLayout { width: 128, ..layout },
                TlasLayout { depth: 128, ..layout }, TlasLayout { height: 64, ..layout },
            ] {
                assert_eq!(slots(Some(previous), false), full);
            }
            assert!(layout.writes(Some(layout), &[], false).is_empty());
        }
    }

    /// TRACED-PACE: a lap copy is kept where a ray from the first lap of at most `reach` can
    /// meet it. Hand-worked on a 512-wide ring (32 chunks of 16) with a reach of 128: the copy
    /// one lap east (+512) of chunk column cx spans [cx*16 + 512, cx*16 + 528); rays reach
    /// x < 512 + 128 (+1 margin), so columns 0..=8 (x0 <= 129) are kept, 9.. are not. One lap
    /// west mirrors it: hi = cx*16 + 16 - 512 >= -129 keeps columns 23.. (cx*16 >= 367).
    #[test]
    fn lap_copies_are_kept_only_within_reach_of_the_first_lap() {
        use super::lap_reaches;
        let period = [512, 512];
        let kept = |lap: (i32, i32)| (0..32u32).filter(|&cx| lap_reaches([cx, 0, 0], lap, period, 128.0)).collect::<Vec<_>>();
        assert_eq!(kept((0, 0)), (0..32).collect::<Vec<_>>(), "the first lap holds every chunk");
        assert_eq!(kept((1, 0)), (0..=8).collect::<Vec<_>>());
        assert_eq!(kept((-1, 0)), (23..32).collect::<Vec<_>>());
        // Two laps out on a 512 ring is beyond any 128 ray.
        assert!(kept((2, 0)).is_empty());
        // In z the same rule, and a corner copy needs both.
        assert!(lap_reaches([0, 0, 31], (1, -1), period, 128.0));
        assert!(!lap_reaches([0, 0, 10], (1, -1), period, 128.0));
        assert!(!lap_reaches([20, 0, 31], (1, -1), period, 128.0));
        // A world narrower than the reach keeps every copy of its laps (64 wide, 2 laps).
        for lap in -2..=2 {
            for cx in 0..4 {
                assert!(lap_reaches([cx, 0, 0], (lap, 0), [64, 64], 128.0), "lap {lap} chunk {cx}");
            }
        }
        // A longer reach (the water's mirror cap) keeps more.
        assert!(!lap_reaches([12, 0, 0], (1, 0), period, 128.0));
        assert!(lap_reaches([12, 0, 0], (1, 0), period, 200.0));
    }

    /// TRACED-PACE: packed slots: every held key owns a distinct slot below the cap, a freed
    /// slot is reused before a new one, a full pack refuses, and holding a key again keeps its
    /// slot.
    #[test]
    fn packed_slots_are_distinct_reused_and_bounded() {
        use super::SlotPack;
        let mut p = SlotPack::default();
        p.reset(10, 3);
        assert_eq!(p.put(7), Some(0));
        assert_eq!(p.put(2), Some(1));
        assert_eq!(p.put(7), Some(0), "a held key keeps its slot");
        assert_eq!(p.put(9), Some(2));
        assert_eq!(p.put(4), None, "three slots, three held");
        assert_eq!(p.live(), 3);
        assert_eq!(p.take(2), Some(1));
        assert_eq!(p.take(2), None, "freed once");
        assert_eq!(p.take(5), None, "never held");
        assert_eq!(p.put(4), Some(1), "the freed slot first");
        assert_eq!(p.live(), 3);
        let held: std::collections::BTreeSet<_> = [7, 4, 9].iter().map(|&k| p.put(k).unwrap()).collect();
        assert_eq!(held.len(), 3, "distinct slots");
        p.reset(10, 5);
        assert_eq!(p.live(), 0);
        assert_eq!(p.put(4), Some(0), "a reset packs from the first slot");
    }

    /// TRACED-PACE: the stop faces are built only where a drawn pass queries mask 2.
    #[test]
    fn stop_faces_are_traced_only_by_the_one_query_sun_or_its_plants() {
        use super::{MeshSun, stops_traced};
        for (plants, feed) in [(false, false), (true, false), (false, true), (true, true)] {
            assert!(stops_traced(MeshSun::Hardware, plants, feed), "the one-query sun traces them");
            assert!(!stops_traced(MeshSun::HardwareTerrain, plants, feed), "the terrain sun never does");
            assert_eq!(stops_traced(MeshSun::HardwarePlantMarch, plants, feed), plants && !feed,
                "the plant-march sun only through a plant shade compiled outside the render feed");
        }
    }

    /// TRACED-PACE: a frame's build takes chunks in order up to `cap` with geometry; empty
    /// ones ride along; at least one; a cap of 0 takes all.
    #[test]
    fn a_frame_builds_at_most_its_cap_of_chunks_with_geometry() {
        use super::blas_share;
        let chunks = [4, 7, 9, 12, 15, 20];
        let costs = |i: usize| i % 2 == 0; // 4, 12, 20 have geometry
        assert_eq!(blas_share(&chunks, costs, 1), 3, "4, 7, 9: 12 would be the second");
        assert_eq!(blas_share(&chunks, costs, 2), 5, "4, 7, 9, 12, 15: 20 would be the third");
        assert_eq!(blas_share(&chunks, costs, 3), 6);
        assert_eq!(blas_share(&chunks, costs, 0), 6);
        assert_eq!(blas_share(&[], costs, 2), 0);
        assert_eq!(blas_share(&[7, 9], costs, 1), 2, "no geometry: all free");
    }

    #[test]
    fn mesh_rtx_shaders_validate() {
        validate(&super::source(true).unwrap());
        validate(&super::source(false).unwrap());
        crate::wgpu_backend::shader::assert_wrap_specialises(&super::source(true).unwrap());
        crate::wgpu_backend::shader::assert_wrap_specialises(&super::source(false).unwrap());
    }
}
