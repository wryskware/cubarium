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

/// The shade passes the mesh path draws with instead of its own (one-sample, multisampled).
pub(super) struct ShadeOverride {
    /// Each kind of [`super::SHADE_ENTRIES`], one sample and multisampled.
    pub(super) pipes: [[wgpu::ComputePipeline; 4]; 2],
    pub(super) group: wgpu::BindGroup,
    /// WATER-SPEED: the water layer's shade and extra passes with its mirror rays (and sun)
    /// in hardware, one sample and multisampled; WATER-V2's screen water with its sun there.
    pub(super) water: Option<[super::water::WaterRtx; 2]>,
    /// RF-SWITCH 4a: the sun these passes trace ([`MeshRtx::shade`] swaps them when it moves).
    pub(super) sun: MeshSun,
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
#[derive(Clone)]
pub struct RtxPipelines {
    device: u64,
    mesh: MeshPipelines,
    layout: wgpu::BindGroupLayout,
    modules: [wgpu::ShaderModule; 2],
    shades: HashMap<MeshSun, [[wgpu::ComputePipeline; 4]; 2]>,
    /// WATER-SPEED: the water shade's passes over the same structures
    /// (`super::water::WaterPipelines::compile_rtx`), and WATER-V2's screen water.
    water: Option<[super::water::WaterRtx; 2]>,
    /// FAR-512: the plant shade pass with its sun in hardware (`None` where it failed to
    /// compile: the plants then march, as before).
    plants: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`] (timing only),
    /// compiled with that sun's mesh passes.
    plants_terrain: Option<crate::wgpu_backend::render_core::life::PlantHwShade>,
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

impl RtxPipelines {
    /// Compile the hardware sun's shade passes ([`MeshSun::Hardware`]: shade and extra, one
    /// sample and multisampled, side by side) for meshes drawn with `mesh`'s pipelines. Blocks
    /// for as long as the driver takes: call it off the frame path.
    pub fn build(gpu: &Gpu, mesh: &MeshPipelines) -> Result<Self> {
        ensure!(gpu.ray_queries(), "the hardware sun needs a device with ray queries");
        let modules = [source(false)?, source(true)?].map(|s| {
            gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("mesh rtx shade"),
                source: wgpu::ShaderSource::Wgsl(s.into()),
            })
        });
        let layout = rt_layout(gpu);
        let mut out = Self { device: gpu.id(), mesh: mesh.clone(), layout: layout.clone(), modules, shades: HashMap::new(), water: None, plants: None, plants_terrain: None };
        // The water's and the plants' passes beside the sun's (a cold ray-query compile is long).
        let (sun, water, plants) = std::thread::scope(|s| {
            let water = s.spawn(|| mesh.compile_water_rtx(gpu, &layout));
            let plants = s.spawn(|| {
                crate::wgpu_backend::render_core::life::build_plant_hw_shade(gpu, &mesh.world_layout, crate::wgpu_backend::shader::Specialization(mesh.spec), mesh.wrap_z, false)
            });
            // RF-SWITCH 4a: the app's terrain-then-plant-march sun beside the full query.
            let sun = out.compile(gpu, &[MeshSun::Hardware, MeshSun::HardwarePlantMarch]);
            (
                sun,
                water.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water's hardware compile panicked"))),
                plants.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the plants' hardware compile panicked"))),
            )
        });
        sun?;
        out.water = Some(water?);
        out.plants = match plants {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("cubarium: the plants' hardware sun failed to compile, they march: {e:#}");
                None
            }
        };
        Ok(out)
    }

    /// Whether these draw meshes of `mesh`'s pipelines on `gpu`: the same device, world layout
    /// and effect switches.
    /// FAR-512: the plant shade pass with its sun in hardware, where it compiled.
    pub(crate) fn plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.plants.as_ref()
    }

    /// STEP4-MEASURE: the plant shade for [`MeshSun::HardwareTerrain`], once compiled.
    pub(crate) fn terrain_plant_shade(&self) -> Option<&crate::wgpu_backend::render_core::life::PlantHwShade> {
        self.plants_terrain.as_ref()
    }

    pub fn fits(&self, gpu: &Gpu, mesh: &MeshPipelines) -> bool {
        self.device == gpu.id() && self.mesh.same(mesh)
    }

    /// Compile the shade passes of each of `suns` not compiled yet, all at once: the wall
    /// time, s.
    fn compile(&mut self, gpu: &Gpu, suns: &[MeshSun]) -> Result<f64> {
        let started = Instant::now();
        let todo: Vec<MeshSun> = suns.iter().copied().filter(|s| *s != MeshSun::March && !self.shades.contains_key(s)).collect();
        if todo.contains(&MeshSun::HardwareTerrain) && self.plants_terrain.is_none() {
            let spec = crate::wgpu_backend::shader::Specialization(self.mesh.spec);
            self.plants_terrain = Some(crate::wgpu_backend::render_core::life::build_plant_hw_shade(gpu, &self.mesh.world_layout, spec, self.mesh.wrap_z, true)?);
        }
        let (modules, mesh, rt) = (&self.modules, &self.mesh, &self.layout);
        let make = |sun: MeshSun, ms: bool, kind: usize| -> Result<wgpu::ComputePipeline> {
            let extra = kind > 0;
            let outs = if extra { &mesh.extra_layouts[usize::from(ms)] } else { &mesh.out_layouts[usize::from(ms)] };
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh rtx shade"),
                bind_group_layouts: &[Some(&mesh.world_layout), Some(&mesh.cam_layout), Some(outs), Some(rt)],
                // RC-LOD's cap (LOD-EDGES' class switch in its w) on the extra pass.
                immediate_size: if extra { super::CAP_IMMEDIATES } else { 0 },
            });
            let mut c: Vec<(&str, f64)> = mesh.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("MR_SUN", match sun {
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
                        module: &modules[usize::from(ms)],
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
        let built: Vec<(MeshSun, [[Result<wgpu::ComputePipeline>; 4]; 2])> = std::thread::scope(|scope| {
            let jobs: Vec<_> = todo
                .iter()
                .map(|&s| {
                    let p = [false, true].map(|ms| [0, 1, 2, 3].map(|kind| scope.spawn(move || make(s, ms, kind))));
                    (s, p)
                })
                .collect();
            jobs.into_iter()
                .map(|(s, p)| {
                    let join = |j: std::thread::ScopedJoinHandle<'_, Result<wgpu::ComputePipeline>>| {
                        j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a hardware sun compile panicked")))
                    };
                    (s, p.map(|kinds| kinds.map(join)))
                })
                .collect()
        });
        for (s, [one, ms]) in built {
            let [a, b, c, d] = one;
            let [e, f, g, h] = ms;
            self.shades.insert(s, [[a?, b?, c?, d?], [e?, f?, g?, h?]]);
        }
        Ok(started.elapsed().as_secs_f64())
    }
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
        };
        mesh.rt_track = true;
        mesh.rt_dirty = (0..n).collect();
        let built = rtx.build(gpu, mesh, wait, true)?;
        rtx.group = group(gpu, "mesh rtx", &rtx.pipes.layout, &[(0, rtx.tlas.as_binding()), (1, rtx.opts.as_entire_binding())]);
        rtx.write_opts(gpu, 0, 8.0, 0, REACH);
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
        let mut out = RtxBuild { stop_chunks: dirty.len(), gpu_ms: f64::NAN, instances: self.instances,
            slots_total: layout.slots(), tlas_recreated: previous != Some(layout), ..Default::default() };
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
        let writes = layout.writes(previous, &slot_dirty, all);
        for (lap_i, (lap, lap_z)) in layout.pairs().enumerate() {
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
        self.layout = Some(layout);
        self.instances = (self.chunks.iter().flatten().count() + self.stops.iter().flatten().count()) * layout.pairs().count();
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
        encoder.build_acceleration_structures(entries.iter(), std::iter::once(&self.tlas));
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
        let p = self.pipes.shades.get(&sun)?;
        Some(ShadeOverride { pipes: p.clone(), group: self.group.clone(), water: self.pipes.water.clone(), sun })
    }

    /// Draw `mesh`'s frames with `sun`'s shade passes, compiled ([`Self::prepare`]), unless it
    /// already draws with that sun's (the frame path's, each frame).
    pub fn shade(&self, mesh: &mut MeshCore, sun: MeshSun) {
        if mesh.rt_shade.as_ref().is_none_or(|s| s.sun != sun) {
            mesh.rt_shade = self.shade_override(sun);
        }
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
            let mut c: Vec<(&str, f64)> = self.pipes.mesh.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("MR_PROBE", f64::from(u8::from(hardware))));
            let p = crate::pipeline_cache::ray_query_turn(|| {
                crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                    label: Some("mesh rtx probe"),
                    layout: Some(&pl),
                    module: &self.pipes.modules[0],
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
