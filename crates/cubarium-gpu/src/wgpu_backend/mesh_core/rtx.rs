//! The mesh path's sun ray traced by the RTX cores against triangle BLASes built from
//! [`MeshCore`]'s chunk meshes, instead of its brick march: RTX-MESH's bake-off (2026-10-20),
//! made the app's sun by RTX-APP (Wrysk, 2026-10-20: "yes enable in app"). On any device
//! opened with ray queries ([`Gpu::ray_queries`]: the app's where the adapter has them and the
//! app allows them, or RTX-TRIAL's own); built only with the `rtx` feature.
//!
//! - **Acceleration structures**: one BLAS a 16^3 chunk over the chunk's terrain quads in the
//!   mesh pool (its Float32x3 positions and the shared u16 quad index, `BLAS_INPUT` on both
//!   on a device that traces), opaque triangles; a TLAS over the chunks times the ring's laps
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
use super::super::timing::Timing;
use super::super::voxel::VoxelRenderer;
use super::mesher;
use super::{MeshCore, MeshPipelines, entry, group, layout, uniform};

pub(crate) const RTX: &str = include_str!("../../../shaders/mesh_rtx.wgsl");
/// The longest ray the TLAS's laps must hold, voxels: the sun's SUN_MARCH cell crossings
/// (world.wgsl), and the probe's reflection ray.
pub const REACH: f32 = 128.0;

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
    /// Each kind of [`super::SHADE_ENTRIES`], one sample and multisampled; `None` for a
    /// sample count whose passes were not compiled (WARM-KEY: that count marches).
    pub(super) pipes: [Option<[wgpu::ComputePipeline; 4]>; 2],
    pub(super) group: wgpu::BindGroup,
    /// WATER-SPEED: the water layer's shade and extra passes with its mirror rays (and sun)
    /// in hardware, one sample and multisampled (each where compiled); WATER-V2's screen
    /// water with its sun there.
    pub(super) water: [Option<super::water::WaterRtx>; 2],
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
    /// Terrain BLASes built (each made anew), and their triangles.
    pub blas: usize,
    pub created: usize,
    pub triangles: u64,
    /// TLAS instances (chunks with faces x laps, both geometries).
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
    /// Whether anything was built (no chunk changed: nothing, not even the TLAS).
    pub built: bool,
    /// WARM-KEY: chunks the first build has still to make, a budget a frame
    /// ([`MeshRtx::with_pipelines_budgeted`]); 0 once the structures are whole (the TLAS
    /// built over every chunk), which a sun may then be traced against.
    pub pending: usize,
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
    fn of(mesh: &MeshCore) -> Self {
        Self {
            chunks: mesh.slots.len(), width: mesh.world[0], height: mesh.world[1], depth: mesh.world[2],
            laps: (REACH / mesh.world[0] as f32).ceil() as u32,
            laps_z: if mesh.pipes.wrap_z { (REACH / mesh.world[2] as f32).ceil() as u32 } else { 0 },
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

    fn create(self, gpu: &Gpu) -> wgpu::Tlas {
        gpu.device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("mesh rtx chunks x laps"), max_instances: self.slots() as u32,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        })
    }
}

struct Chunk {
    blas: wgpu::Blas,
    /// The terrain it was built from ([`super::Slot::terrain`], and its quads).
    hash: u64,
    quads: u32,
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
    shades: HashMap<RtxMode, [wgpu::ComputePipeline; 4]>,
    /// WATER-SPEED: the water shade's passes over the same structures
    /// (`super::water::WaterPipelines::compile_rtx`), and WATER-V2's screen water, one sample
    /// and multisampled, each where a mode of that count was asked for.
    water: [Option<super::water::WaterRtx>; 2],
    /// FAR-512: the plant shade pass with its sun in hardware (`None` where it failed to
    /// compile: the plants then march, as before).
    plants: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
    figures: Option<crate::wgpu_backend::render_core::life::FigureHwShade>,
    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`] (timing only),
    /// compiled with that sun's mesh passes.
    plants_terrain: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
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
        ms.replace("texture_multisampled_2d<u32>", "texture_2d<u32>")
            .replace("i32(textureNumSamples(visTex))", "1")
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
/// compiled (each four pipelines, [`super::SHADE_ENTRIES`]), and the sample counts (false one
/// sample, true multisampled) whose water passes are not (each three). The march needs none.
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

/// Ray-query pipelines a set compiles for `shades` modes and `water` sample counts (one
/// validation scope each: [`RtxPipelines::compiles`]).
pub fn pipelines_for(shades: usize, water: usize) -> usize {
    shades * super::SHADE_ENTRIES.len() + water * 3
}

impl RtxPipelines {
    /// Compile the hardware sun's shade passes in every mode ([`RtxMode::ALL`]: both hardware
    /// suns, one sample and multisampled) for meshes drawn with `mesh`'s pipelines: the trials'
    /// and benches'. Blocks for as long as the driver takes: call it off the frame path.
    pub fn build(gpu: &Gpu, mesh: &MeshPipelines) -> Result<Self> {
        Self::build_for(gpu, mesh, &RtxMode::ALL)
    }

    /// **The hardware sun's passes for `modes` alone** (WARM-KEY), with the water's for their
    /// sample counts and the plants' beside them: what an app draws with, the rest on demand
    /// ([`Self::with_modes`]). Blocks for as long as the driver takes.
    pub fn build_for(gpu: &Gpu, mesh: &MeshPipelines, modes: &[RtxMode]) -> Result<Self> {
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
            figures: None,
            plants_terrain: None,
            serial: next_set(),
        };
        out.add(gpu, modes, true)?;
        Ok(out)
    }

    /// **These and `modes` too** (WARM-KEY, compiled on demand off the frame path): a copy with
    /// the passes it lacked compiled (the same modules, layout and plants). Blocks for as long
    /// as the driver takes.
    pub fn with_modes(&self, gpu: &Gpu, modes: &[RtxMode]) -> Result<Self> {
        let mut out = self.clone();
        out.add(gpu, modes, false)?;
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
            if self.water[i].is_none() && other.water[i].is_some() {
                self.water[i] = other.water[i].clone();
                took = true;
            }
            if self.modules[i].is_none() {
                self.modules[i] = other.modules[i].clone();
            }
        }
        if self.plants.is_none() && other.plants.is_some() {
            self.plants = other.plants.clone();
            took = true;
        }
        if self.figures.is_none() && other.figures.is_some() {
            self.figures = other.figures.clone();
            took = true;
        }
        if self.plants_terrain.is_none() && other.plants_terrain.is_some() {
            self.plants_terrain = other.plants_terrain.clone();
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

    /// Whether these draw `mode` (its shade passes and its sample count's water); the march
    /// always.
    pub fn has(&self, mode: RtxMode) -> bool {
        !mode.traced() || (self.shades.contains_key(&mode) && self.water[usize::from(mode.multisampled)].is_some())
    }

    /// The modes these draw.
    pub fn modes(&self) -> Vec<RtxMode> {
        let mut m: Vec<RtxMode> = self.shades.keys().copied().filter(|m| self.has(*m)).collect();
        m.sort_by_key(|m| (m.sun as u8, m.multisampled));
        m
    }

    /// Ray-query pipelines compiled into these (the shades' and the water's, each created in a
    /// validation scope of its own: one compile thread each; the plants' not counted).
    pub fn compiles(&self) -> usize {
        pipelines_for(self.shades.len(), self.water.iter().flatten().count())
    }

    /// Compile what these lack for `modes`, the water's and (`plants`, where not yet here) the
    /// plants' beside the shades' (a cold ray-query compile is long).
    fn add(&mut self, gpu: &Gpu, modes: &[RtxMode], plants: bool) -> Result<()> {
        let have: Vec<RtxMode> = self.shades.keys().copied().collect();
        let (todo, water_todo) = missing(&have, [self.water[0].is_some(), self.water[1].is_some()], modes);
        for ms in [false, true] {
            if todo.iter().any(|m| m.multisampled == ms) {
                self.module(gpu, ms)?;
            }
        }
        let figures = plants && self.figures.is_none();
        let plants = plants && self.plants.is_none();
        // STEP4-MEASURE: the timing-only terrain sun's plant shade, with its first mode.
        let terrain = todo.iter().any(|m| m.sun == MeshSun::HardwareTerrain) && self.plants_terrain.is_none();
        let (modules, mesh, layout) = (&self.modules, &self.mesh, &self.layout);
        let plant_shade = |terrain_only: bool| {
            let spec = crate::wgpu_backend::shader::Specialization(mesh.spec);
            crate::wgpu_backend::render_core::life::build_plant_hw_shade(gpu, &mesh.world_layout, spec, mesh.wrap_z, terrain_only)
        };
        let (sun, water, plants, terrain, figures) = std::thread::scope(|s| {
            let water: Vec<_> = water_todo.iter().map(|&ms| (ms, s.spawn(move || mesh.compile_water_rtx(gpu, layout, ms)))).collect();
            let plants = plants.then(|| s.spawn(|| plant_shade(false)));
            let terrain = terrain.then(|| s.spawn(|| plant_shade(true)));
            let figures = figures.then(|| s.spawn(|| {
                let spec = crate::wgpu_backend::shader::Specialization(mesh.spec);
                crate::wgpu_backend::render_core::life::build_figure_hw_shade(gpu, &mesh.world_layout, spec, mesh.wrap_z)
            }));
            // RF-SWITCH 4a: the app's terrain-then-plant-march sun, beside any other asked for.
            let sun = compile_shades(gpu, modules, mesh, layout, &todo);
            let water: Vec<(bool, Result<super::water::WaterRtx>)> = water
                .into_iter()
                .map(|(ms, j)| (ms, j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water's hardware compile panicked")))))
                .collect();
            let plants = plants.map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the plants' hardware compile panicked"))));
            let terrain = terrain.map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the terrain sun's plant compile panicked"))));
            let figures = figures.map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the figures' hardware compile panicked"))));
            (sun, water, plants, terrain, figures)
        });
        // Renewed before any pass goes in: a set left half-filled by a failure is new too.
        if !sun.is_empty() || !water.is_empty() || matches!(plants, Some(Ok(_))) || terrain.is_some() || matches!(figures, Some(Ok(_))) {
            self.serial = next_set();
        }
        if let Some(t) = terrain {
            self.plants_terrain = Some(t?);
        }
        for (m, p) in sun {
            let [a, b, c, d] = p;
            self.shades.insert(m, [a?, b?, c?, d?]);
        }
        for (ms, w) in water {
            self.water[usize::from(ms)] = Some(w?);
        }
        match plants {
            Some(Ok(p)) => self.plants = Some(p),
            Some(Err(e)) => eprintln!("cubarium: the plants' hardware sun failed to compile, they march: {e:#}"),
            None => {}
        }
        match figures {
            Some(Ok(p)) => self.figures = Some(p),
            Some(Err(e)) => eprintln!("cubarium: the figures' hardware sun failed to compile, they march: {e:#}"),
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
    pub(crate) fn plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.plants.as_ref()
    }

    pub(crate) fn figure_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::FigureHwShade> {
        self.figures.as_ref()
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
        self.add(gpu, &modes, false)?;
        Ok(started.elapsed().as_secs_f64())
    }
}

/// Each of `todo`'s four shade passes, every one on a compile thread of its own (a cold
/// ray-query compile is long; [`crate::pipeline_cache::ray_query_turn`] bounds how many run
/// at once). Error scopes are per thread, so each compile has its own: one scope serves one
/// thread's one pipeline.
fn compile_shades(
    gpu: &Gpu,
    modules: &[Option<wgpu::ShaderModule>; 2],
    mesh: &MeshPipelines,
    rt: &wgpu::BindGroupLayout,
    todo: &[RtxMode],
) -> Vec<(RtxMode, [Result<wgpu::ComputePipeline>; 4])> {
    let make = |mode: RtxMode, kind: usize| -> Result<wgpu::ComputePipeline> {
        let ms = mode.multisampled;
        let module = modules[usize::from(ms)].as_ref().context("the hardware sun's shade module was not made")?;
        let extra = kind > 0;
        let outs = if extra { &mesh.extra_layouts[usize::from(ms)] } else { &mesh.out_layouts[usize::from(ms)] };
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh rtx shade"),
            bind_group_layouts: &[Some(&mesh.world_layout), Some(&mesh.cam_layout), Some(outs), Some(rt)],
            // RC-LOD's cap (LOD-EDGES' class switch in its w) on the extra pass.
            immediate_size: if extra { super::CAP_IMMEDIATES } else { 0 },
        });
        let mut c: Vec<(&str, f64)> = mesh.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        c.push(("MR_SUN", match mode.sun {
            MeshSun::HardwareTerrain => 2.0,
            MeshSun::HardwarePlantMarch => 3.0,
            _ => 1.0,
        }));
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
        let jobs: Vec<_> = todo.iter().map(|&m| (m, [0, 1, 2, 3].map(|kind| scope.spawn(move || make(m, kind))))).collect();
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

fn new_blas(gpu: &Gpu, size: wgpu::BlasTriangleGeometrySizeDescriptor) -> wgpu::Blas {
    gpu.device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: None,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![size] },
    )
}

pub struct MeshRtx {
    width: u32,
    side_laps: u32,
    /// WRAP-RENDER: the world's depth, and the laps in z the TLAS holds either side of the
    /// first (0 on a ring; on a torus enough for a SUN_MARCH ray, as in x).
    depth: u32,
    side_laps_z: u32,
    chunks: Vec<Option<Chunk>>,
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
    /// WARM-KEY: the first build's chunks still to make, and the terrain quads a frame it
    /// makes ([`Self::with_pipelines_budgeted`]; 0: the whole first build at once), with the
    /// layout it was started for.
    pending: Vec<usize>,
    budget: u64,
    staging: Option<TlasLayout>,
}

/// WARM-KEY: how many of `pending`'s chunks (in order) one frame of a budgeted first build
/// makes: chunks until their terrain quads (`quads`) reach `budget`, at least one while any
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
        Self::make(gpu, mesh, pipes, 0, wait)
    }

    /// **The acceleration structures over `mesh` made over frames** (WARM-KEY, the frame
    /// path): this call and each [`Self::sync_frame`] after it make the next chunks' BLASes up
    /// to `quads` terrain quads ([`first_share`]; remeshed chunks join the queue), none
    /// waited on, and the TLAS over all of them with the last. Until then the structures are
    /// not [`Self::complete`] and no sun may be traced against them ([`Self::shade`] gives the
    /// march). `quads` 0 makes them all now, as [`Self::with_pipelines`].
    pub fn with_pipelines_budgeted(gpu: &Gpu, mesh: &mut MeshCore, pipes: RtxPipelines, quads: u64) -> Result<(Self, RtxBuild)> {
        Self::make(gpu, mesh, pipes, quads, false)
    }

    /// Whether the structures are whole: the TLAS built over every chunk's BLAS.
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

    fn make(gpu: &Gpu, mesh: &mut MeshCore, pipes: RtxPipelines, budget: u64, wait: bool) -> Result<(Self, RtxBuild)> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries (Gpu::ray_queries)");
        ensure!(pipes.fits(gpu, &mesh.pipes), "these hardware sun pipelines were built for another device or mesh pipelines");
        ensure!(
            mesh.positions.usage().contains(wgpu::BufferUsages::BLAS_INPUT),
            "the mesh pool was made without BLAS_INPUT"
        );
        let width = mesh.world[0];
        let side_laps = (REACH / width as f32).ceil() as u32;
        let depth = mesh.world[2];
        let side_laps_z = if mesh.pipes.wrap_z { (REACH / depth as f32).ceil() as u32 } else { 0 };
        let n = mesh.slots.len();
        ensure!(n < 1 << 24, "the chunk index rides in 24 bits of instance data");
        let tlas = TlasLayout::of(mesh).create(gpu);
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
            chunks: (0..n).map(|_| None).collect(),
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
            pending: if budget > 0 { (0..n).collect() } else { Vec::new() },
            budget,
            staging: (budget > 0).then(|| TlasLayout::of(mesh)),
        };
        mesh.rt_track = true;
        mesh.rt_dirty = if budget > 0 { Vec::new() } else { (0..n).collect() };
        rtx.write_opts(gpu, 0, 8.0, 0, REACH);
        let built = rtx.build(gpu, mesh, wait, true)?;
        if rtx.complete() {
            rtx.group = group(gpu, "mesh rtx", &rtx.pipes.layout, &[(0, rtx.tlas.as_binding()), (1, rtx.opts.as_entire_binding())]);
        }
        gpu.check_alive()?;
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

    /// Rebuild every chunk's BLASes (made anew), both geometries, and the TLAS (waited on).
    pub fn rebuild_all(&mut self, gpu: &Gpu, mesh: &mut MeshCore) -> Result<RtxBuild> {
        self.chunks.iter_mut().for_each(|c| *c = None);
        self.stops.iter_mut().for_each(|s| *s = None);
        mesh.rt_dirty = (0..mesh.slots.len()).collect();
        self.build(gpu, mesh, true, true)
    }

    /// Bring the acceleration structures up to the chunks `mesh` remeshed since the last
    /// sync: those whose terrain changed get a new terrain BLAS, those whose stop faces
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
        if self.budget > 0 && !self.complete() {
            if !wait {
                return self.first_step(gpu, mesh, wait);
            }
            // A waited build (a measurement) finishes a budgeted first build at once.
            let layout = TlasLayout::of(mesh);
            if self.staging != Some(layout) {
                self.restart(gpu, layout);
            }
            self.pending.clear();
            self.staging = None;
            mesh.rt_dirty = (0..mesh.slots.len()).collect();
            let budget = std::mem::replace(&mut self.budget, 0);
            let out = self.build(gpu, mesh, wait, true);
            self.budget = budget;
            let out = out?;
            self.group = group(gpu, "mesh rtx", &self.pipes.layout, &[(0, self.tlas.as_binding()), (1, self.opts.as_entire_binding())]);
            if let Some(shade) = mesh.rt_shade.as_mut() {
                shade.group = self.group.clone();
            }
            return Ok(out);
        }
        let started = Instant::now();
        let layout = TlasLayout::of(mesh);
        let previous = self.layout;
        let all = all || previous != Some(layout);
        if previous.is_some_and(|p| p != layout) {
            // A new chunk stride or lap set invalidates every slot and custom chunk index.
            self.tlas = layout.create(gpu);
            self.chunks = (0..layout.chunks).map(|_| None).collect();
            self.stops = (0..layout.chunks).map(|_| None).collect();
            self.width = layout.width;
            self.depth = layout.depth;
            self.side_laps = layout.laps;
            self.side_laps_z = layout.laps_z;
            self.write_opts(gpu, 0, 8.0, 0, REACH);
        }
        let mut dirty = std::mem::take(&mut mesh.rt_dirty);
        if all { dirty = (0..layout.chunks).collect(); }
        dirty.sort_unstable();
        dirty.dedup();
        self.build_set(gpu, mesh, layout, previous, dirty, all, wait, true, started)
    }

    /// A first build's structures made anew for `layout`: nothing built yet.
    fn restart(&mut self, gpu: &Gpu, layout: TlasLayout) {
        self.tlas = layout.create(gpu);
        self.chunks = (0..layout.chunks).map(|_| None).collect();
        self.stops = (0..layout.chunks).map(|_| None).collect();
        self.width = layout.width;
        self.depth = layout.depth;
        self.side_laps = layout.laps;
        self.side_laps_z = layout.laps_z;
        self.write_opts(gpu, 0, 8.0, 0, REACH);
    }

    /// One frame's share of a budgeted first build ([`Self::with_pipelines_budgeted`]): the
    /// next chunks' BLASes, and with the last of them the TLAS over every chunk.
    fn first_step(&mut self, gpu: &Gpu, mesh: &mut MeshCore, wait: bool) -> Result<RtxBuild> {
        let started = Instant::now();
        let layout = TlasLayout::of(mesh);
        if self.staging != Some(layout) {
            // The chunks moved under the build (a new stride or world): start it again.
            self.restart(gpu, layout);
            self.pending = (0..layout.chunks).collect();
            self.staging = Some(layout);
        }
        // Chunks remeshed since the last step are made (again) in their turn.
        self.pending.append(&mut mesh.rt_dirty);
        self.pending.sort_unstable();
        self.pending.dedup();
        self.pending.retain(|&i| i < layout.chunks);
        let take = first_share(&self.pending, |i| u64::from(mesh.slots[i].quads), self.budget);
        let step: Vec<usize> = self.pending.drain(..take).collect();
        let last = self.pending.is_empty();
        let mut out = self.build_set(gpu, mesh, layout, None, step, last, wait, last, started)?;
        out.pending = self.pending.len();
        if last {
            self.staging = None;
            self.group = group(gpu, "mesh rtx", &self.pipes.layout, &[(0, self.tlas.as_binding()), (1, self.opts.as_entire_binding())]);
            if let Some(shade) = mesh.rt_shade.as_mut() {
                shade.group = self.group.clone();
            }
        }
        gpu.check_alive()?;
        Ok(out)
    }

    /// Build `dirty`'s chunks' BLASes (both geometries, where they changed) and, with `tlas`,
    /// write the slots and build the TLAS over every chunk (`all`: every slot written).
    #[allow(clippy::too_many_arguments)]
    fn build_set(&mut self, gpu: &Gpu, mesh: &mut MeshCore, layout: TlasLayout, previous: Option<TlasLayout>, dirty: Vec<usize>, all: bool, wait: bool, tlas: bool, started: Instant) -> Result<RtxBuild> {
        let mut out = RtxBuild { stop_chunks: dirty.len(), gpu_ms: f64::NAN, instances: self.instances,
            slots_total: layout.slots(), tlas_recreated: tlas && previous != Some(layout), ..Default::default() };
        if dirty.is_empty() && !all {
            return Ok(out);
        }
        let mut changed = all;
        let mut slot_dirty = Vec::new();
        // The stop faces of the remeshed chunks, from the CPU-side classes, over the threads.
        let t = Instant::now();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let faces: Vec<Vec<[f32; 3]>> = {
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
            changed = true;
            slot_dirty.push(i);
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
            self.stops[i] = Some(Stops { blas: new_blas(gpu, stop_sizes(quads)), vertices, positions: f });
            stop_built.push((i, quads));
        }
        out.stop_blas = stop_built.len();
        out.stop_triangles = self.stops.iter().flatten().map(|s| s.positions.len() as u64 / 2).sum();
        out.stop_cells = mesh.cells.iter().map(|c| c.1.len() as u64).sum();
        out.stop_ms = t.elapsed().as_secs_f64() * 1e3;
        // The terrain: a new BLAS where a remeshed chunk's terrain quads changed.
        let mut built = Vec::new();
        for &i in &dirty {
            let s = mesh.slots[i];
            if s.quads == 0 {
                if self.chunks[i].take().is_some() {
                    changed = true;
                    slot_dirty.push(i);
                }
                continue;
            }
            if self.chunks[i].as_ref().is_some_and(|c| c.hash == s.terrain && c.quads == s.quads) {
                continue;
            }
            self.chunks[i] = Some(Chunk { blas: new_blas(gpu, blas_sizes(s.quads)), hash: s.terrain, quads: s.quads });
            out.created += 1;
            slot_dirty.push(i);
            built.push((i, s.quads));
            out.triangles += u64::from(s.quads) * 2;
            changed = true;
        }
        out.blas = built.len();
        if !changed {
            out.wall_ms = started.elapsed().as_secs_f64() * 1e3;
            return Ok(out);
        }
        out.built = true;
        // Keep the exact lap/chunk/mask ordering; untouched slots retain their BLAS handles.
        slot_dirty.sort_unstable();
        slot_dirty.dedup();
        let writes = if tlas { layout.writes(previous, &slot_dirty, all) } else { Vec::new() };
        for (lap_i, (lap, lap_z)) in layout.pairs().enumerate().filter(|_| tlas) {
            let t = [1.0, 0.0, 0.0, lap as f32 * self.width as f32, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, lap_z as f32 * self.depth as f32];
            for &i in &writes {
                let terrain = self.chunks[i].as_ref().map(|c| wgpu::TlasInstance::new(&c.blas, t, i as u32, 0x01));
                let stops = self.stops[i].as_ref().map(|s| wgpu::TlasInstance::new(&s.blas, t, i as u32, 0x02));
                let [a, b] = layout.chunk_slots(lap_i, i);
                *self.tlas.get_mut_single(a).context("TLAS slot")? = terrain;
                *self.tlas.get_mut_single(b).context("TLAS slot")? = stops;
                out.slots_written += 2;
            }
        }
        if tlas {
            self.layout = Some(layout);
            self.instances = (self.chunks.iter().flatten().count() + self.stops.iter().flatten().count()) * layout.pairs().count();
        }
        out.instances = self.instances;
        let sizes: Vec<_> = built.iter().map(|&(_, q)| blas_sizes(q)).collect();
        let mut entries: Vec<_> = built
            .iter()
            .zip(&sizes)
            .map(|(&(i, _), size)| wgpu::BlasBuildEntry {
                blas: &self.chunks[i].as_ref().unwrap().blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: &mesh.positions,
                    first_vertex: mesh.slots[i].base,
                    vertex_stride: 12,
                    index_buffer: Some(&mesh.quad_index),
                    first_index: Some(0),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            })
            .collect();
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
        let submission = gpu.queue.submit([encoder.finish()]);
        if wait {
            gpu.wait(Some(submission), std::time::Duration::from_secs(60))?;
            self.build_timing.retire();
            gpu.check_alive()?;
        }
        if previous.is_some_and(|p| p != layout) {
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

    /// WARM-KEY: **a set compiles only the modes asked for and their sample counts' water**:
    /// the app's one mode (the plant-march sun, multisampled) is 4 shade passes and 3 water
    /// passes, against 16 and 6 for every mode; a mode already here, or the march, costs
    /// nothing; a second mode at the same sample count needs no more water.
    #[test]
    fn missing_counts_only_the_asked_modes_and_their_waters() {
        use super::{MeshSun, RtxMode, missing, pipelines_for};
        let app = RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: true };
        let (shades, water) = missing(&[], [false, false], &[app]);
        assert_eq!((shades.clone(), water.clone()), (vec![app], vec![true]));
        assert_eq!(pipelines_for(shades.len(), water.len()), 4 + 3);
        let (all, all_water) = missing(&[], [false, false], &RtxMode::ALL);
        assert_eq!(pipelines_for(all.len(), all_water.len()), 16 + 6, "every mode: both suns, both sample counts");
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

    #[test]
    fn mesh_rtx_shaders_validate() {
        validate(&super::source(true).unwrap());
        validate(&super::source(false).unwrap());
        crate::wgpu_backend::shader::assert_wrap_specialises(&super::source(true).unwrap());
        crate::wgpu_backend::shader::assert_wrap_specialises(&super::source(false).unwrap());
    }
}
