//! RTX-MESH (2026-10-20): the mesh path's sun ray traced by the RTX cores against triangle
//! BLASes built from [`MeshCore`]'s chunk meshes, beside its brick march, for the bake-off.
//! Headless, on the RTX trial's own device ([`crate::Gpu::open_ray_query_trial`]); built only
//! with the `rtx-trial` feature.
//!
//! - **Acceleration structures**: one BLAS a 16^3 chunk over the chunk's slot in the mesh
//!   pool (its Float32x3 positions and the shared u16 quad index, `BLAS_INPUT` on both when
//!   the device can trace), opaque triangles; a TLAS over the chunks times the ring's laps
//!   (the first lap and enough either side for a SUN_MARCH ray, each an instance shifted by
//!   whole laps). A remesh marks its chunks; [`MeshRtx::sync`] rebuilds those BLASes (a new
//!   one where a chunk outgrew or moved its slot) and the TLAS.
//! - **What else stops the sun** (logs, interim animals, trunks, the crown cells their hash
//!   does not let through): a second geometry, one BLAS a chunk of greedy faces round those
//!   cells (classified on the GPU by the shader's own rule, `mrStopBits`, read back and
//!   meshed by the terrain's mesher), non-opaque, so the shader sees each face it meets and
//!   weighs the cell behind it as the march does (CELL-SHRINK's part-size cells included).
//! - **Shading** (`shaders/mesh_rtx.wgsl`): the mesh path's shade passes with the core's
//!   `rcSun` swapped for one query over both geometries ([`MeshSun::Hardware`]); for the
//!   bake-off also the terrain query then the march over the bricks holding sun-stopping
//!   parts ([`MeshSun::HardwarePlantMarch`]), and the terrain query alone
//!   ([`MeshSun::HardwareTerrain`], timing only).
//! - **Probe** ([`MeshRtx::probe`]): AO and reflection rays from the mesh path's surface, by
//!   the march or the hardware, timed and never drawn.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::super::Gpu;
use super::super::timing::Timing;
use super::super::voxel::VoxelRenderer;
use super::mesher::{self, Solid};
use super::{MeshCore, entry, group, layout, uniform};

const RTX: &str = include_str!("../../../shaders/mesh_rtx.wgsl");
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
    pub(super) pipes: [(wgpu::ComputePipeline, wgpu::ComputePipeline); 2],
    pub(super) group: wgpu::BindGroup,
}

/// What a build or rebuild cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct RtxBuild {
    /// BLASes built, of them made anew, and their triangles.
    pub blas: usize,
    pub created: usize,
    pub triangles: u64,
    /// TLAS instances (chunks with faces x laps, both geometries).
    pub instances: usize,
    /// The sun-stopping cells' geometry, when rebuilt: chunks remeshed, BLASes rebuilt,
    /// their triangles (all chunks), cells, and the CPU time of reading back and meshing, ms.
    pub stop_chunks: usize,
    pub stop_blas: usize,
    pub stop_triangles: u64,
    pub stop_cells: u64,
    pub stop_ms: f64,
    /// GPU time of the BLAS and TLAS builds, ms; wall time of the whole rebuild, ms.
    pub gpu_ms: f64,
    pub wall_ms: f64,
}

struct Chunk {
    blas: wgpu::Blas,
    base: u32,
    cap: u32,
}

/// The sun-stopping cells' geometry.
struct Stops {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    bits: wgpu::Buffer,
    readback: wgpu::Buffer,
    words: u32,
    solid: Solid,
    meshes: Vec<Vec<[f32; 3]>>,
    blas: Vec<Option<wgpu::Blas>>,
    vertices: Option<wgpu::Buffer>,
    firsts: Vec<u32>,
    index: wgpu::Buffer,
    index_quads: u32,
}

pub struct MeshRtx {
    width: u32,
    side_laps: u32,
    chunks: Vec<Option<Chunk>>,
    stops: Stops,
    tlas: wgpu::Tlas,
    opts: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    modules: [wgpu::ShaderModule; 2],
    constants: Vec<(String, f64)>,
    shades: HashMap<(MeshSun, bool), ShadeOverride>,
    probe_layout: wgpu::BindGroupLayout,
    probes: HashMap<bool, wgpu::ComputePipeline>,
    probe_target: Option<((u32, u32), wgpu::Texture, wgpu::TextureView)>,
    build_timing: Timing,
    probe_timing: Timing,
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

fn blas_sizes(cap: u32) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: cap * 4,
        index_format: Some(wgpu::IndexFormat::Uint16),
        index_count: Some(cap * 6),
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    }
}

impl MeshRtx {
    /// The trial over `mesh` (drawn from `renderer`'s world): its pipelines' module, and the
    /// acceleration structures built from every chunk's mesh.
    pub fn new(gpu: &Gpu, mesh: &mut MeshCore, renderer: &VoxelRenderer) -> Result<(Self, RtxBuild)> {
        ensure!(
            gpu.device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY),
            "RTX-MESH needs the trial's own device (Gpu::open_ray_query_trial)"
        );
        ensure!(
            mesh.positions.usage().contains(wgpu::BufferUsages::BLAS_INPUT),
            "the mesh pool was made without BLAS_INPUT"
        );
        let p = renderer.params();
        let width = p.width;
        let side_laps = (REACH / width as f32).ceil() as u32;
        let n = mesh.slots.len();
        let instances = 2 * n * (1 + 2 * side_laps as usize);
        ensure!(n < 1 << 24, "the chunk index rides in 24 bits of instance data");
        let tlas = gpu.device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("mesh rtx chunks x laps"),
            max_instances: instances as u32,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        let opts = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh rtx opts"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let rt_layout = layout(gpu, "mesh rtx", &[
            entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }, cs),
            entry(1, uniform(false), cs),
        ]);
        let probe_layout = layout_probe(gpu);
        let sources = [source(false)?, source(true)?];
        let module = naga::front::wgsl::parse_str(&sources[1])
            .map_err(|e| anyhow::anyhow!("mesh_rtx.wgsl: {}", e.emit_to_string(&sources[1])))?;
        let mut spec = super::super::shader::Specialization([false; 12]);
        for (i, &v) in p.effects.spec_constants(p.lit).iter().enumerate() {
            spec.0[i] = v != 0;
        }
        spec.0[11] = true;
        let constants = super::super::shader::constants(&module, spec);
        let modules = sources.map(|s| {
            gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("mesh rtx shade"),
                source: wgpu::ShaderSource::Wgsl(s.into()),
            })
        });
        let (world_layout, _) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        let stop_layout = layout(gpu, "mesh rtx stops", &[entry(14, wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        }, cs)]);
        let words = p.width.div_ceil(32);
        let bytes = u64::from(words) * u64::from(p.height) * u64::from(p.depth) * 4;
        let bits = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh rtx stop bits"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("mesh rtx stop bits readback"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let stop_pipeline = {
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh rtx stops"),
                bind_group_layouts: &[Some(world_layout), None, Some(&stop_layout)],
                immediate_size: 0,
            });
            let c: Vec<(&str, f64)> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("mesh rtx stops"),
                layout: Some(&pl),
                module: &modules[0],
                entry_point: Some("mrStopBits"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &c,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let stops = Stops {
            pipeline: stop_pipeline,
            group: group(gpu, "mesh rtx stops", &stop_layout, &[(14, bits.as_entire_binding())]),
            bits,
            readback,
            words,
            solid: Solid::new([p.width, p.height, p.depth]),
            meshes: vec![Vec::new(); n],
            blas: (0..n).map(|_| None).collect(),
            vertices: None,
            firsts: vec![0; n],
            index: quad_index(gpu, 1024),
            index_quads: 1024,
        };
        let mut rtx = Self {
            width,
            side_laps,
            chunks: (0..n).map(|_| None).collect(),
            stops,
            tlas,
            opts,
            // Placeholder until the TLAS is built (a group may not hold an unbuilt TLAS).
            group: group(gpu, "mesh rtx placeholder", &layout(gpu, "empty", &[]), &[]),
            layout: rt_layout,
            modules,
            constants,
            shades: HashMap::new(),
            probe_layout,
            probes: HashMap::new(),
            probe_target: None,
            build_timing: Timing::default(),
            probe_timing: Timing::default(),
        };
        mesh.rt_dirty = (0..n).collect();
        let built = rtx.sync_stops(gpu, mesh, renderer)?;
        rtx.group = group(gpu, "mesh rtx", &rtx.layout, &[(0, rtx.tlas.as_binding()), (1, rtx.opts.as_entire_binding())]);
        rtx.write_opts(gpu, 0, 8.0, 0, REACH);
        gpu.check_alive()?;
        Ok((rtx, built))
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

    /// Rebuild every chunk's BLASes (made anew), both geometries, and the TLAS.
    pub fn rebuild_all(&mut self, gpu: &Gpu, mesh: &mut MeshCore, renderer: &VoxelRenderer) -> Result<RtxBuild> {
        self.chunks.iter_mut().for_each(|c| *c = None);
        self.stops.meshes.iter_mut().for_each(Vec::clear);
        self.stops.blas.iter_mut().for_each(|b| *b = None);
        mesh.rt_dirty = (0..mesh.slots.len()).collect();
        self.sync_stops(gpu, mesh, renderer)
    }

    /// Rebuild the terrain BLASes of the chunks `mesh` remeshed since the last sync (a new
    /// BLAS where a chunk outgrew its old one or moved), and the TLAS: a dig's cost.
    pub fn sync(&mut self, gpu: &Gpu, mesh: &mut MeshCore) -> Result<RtxBuild> {
        self.build(gpu, mesh, None)
    }

    /// As [`MeshRtx::sync`], and the sun-stopping cells classified afresh from `renderer`'s
    /// volume, those chunks' faces remeshed and their BLASes rebuilt where they changed: an
    /// update of the core's dirty tiles.
    pub fn sync_stops(&mut self, gpu: &Gpu, mesh: &mut MeshCore, renderer: &VoxelRenderer) -> Result<RtxBuild> {
        self.build(gpu, mesh, Some(renderer))
    }

    /// Classify, read back and mesh the stopping cells of `chunks`: the chunks whose faces
    /// changed.
    fn mesh_stops(&mut self, gpu: &Gpu, mesh: &MeshCore, renderer: &VoxelRenderer, chunks: &[usize]) -> Result<Vec<usize>> {
        let (_, world) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        let st = &mut self.stops;
        let [w, h, d] = mesh.world;
        let mut encoder = gpu.encoder("mesh rtx stops");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("mesh rtx stops"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&st.pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(2, &st.group, &[]);
            pass.dispatch_workgroups((st.words * h).div_ceil(64), d, 1);
        }
        encoder.copy_buffer_to_buffer(&st.bits, 0, &st.readback, 0, st.bits.size());
        let submission = gpu.queue.submit([encoder.finish()]);
        let slice = st.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        super::wait(gpu, submission)?;
        {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("stop bits readback: {e:?}"))?;
            let words: &[u32] = bytemuck::cast_slice(&bytes);
            let mut solid = Solid::new([w, h, d]);
            for (i, &bits) in words.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                let i = i as u32;
                let (wx, row) = (i % st.words, i / st.words);
                let (y, z) = (row % h, row / h);
                for b in 0..32 {
                    if bits & (1 << b) != 0 {
                        solid.set(wx * 32 + b, y, z, true);
                    }
                }
            }
            st.solid = solid;
        }
        st.readback.unmap();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
        let per = chunks.len().div_ceil(threads).max(1);
        let solid = &st.solid;
        let meshed: Vec<Vec<[f32; 3]>> = std::thread::scope(|s| {
            let jobs: Vec<_> = chunks
                .chunks(per)
                .map(|part| s.spawn(move || part.iter().map(|&i| mesher::mesh_chunk(solid, mesh.chunk_at(i)).positions).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("stop mesher thread")).collect()
        });
        let mut changed = Vec::new();
        for (&i, m) in chunks.iter().zip(meshed) {
            if st.meshes[i] != m || (st.blas[i].is_none() && !m.is_empty()) {
                st.meshes[i] = m;
                changed.push(i);
            }
        }
        Ok(changed)
    }

    fn build(&mut self, gpu: &Gpu, mesh: &mut MeshCore, renderer: Option<&VoxelRenderer>) -> Result<RtxBuild> {
        let started = Instant::now();
        let mut dirty = std::mem::take(&mut mesh.rt_dirty);
        dirty.sort_unstable();
        dirty.dedup();
        let mut out = RtxBuild::default();
        // The sun-stopping cells' faces: the dirty chunks remeshed, one vertex buffer for all.
        let mut stop_built = Vec::new();
        if let Some(renderer) = renderer {
            let t = Instant::now();
            let changed = self.mesh_stops(gpu, mesh, renderer, &dirty)?;
            let st = &mut self.stops;
            out.stop_chunks = dirty.len();
            if !changed.is_empty() {
                let total: usize = st.meshes.iter().map(Vec::len).sum();
                let mut all = Vec::with_capacity(total);
                for (i, m) in st.meshes.iter().enumerate() {
                    st.firsts[i] = all.len() as u32;
                    all.extend_from_slice(m);
                }
                let vertices = gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("mesh rtx stop faces"),
                    size: (all.len() as u64 * 12).max(16),
                    usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&all));
                st.vertices = Some(vertices);
                let most = changed.iter().map(|&i| st.meshes[i].len() as u32 / 4).max().unwrap_or(0);
                if most > st.index_quads {
                    st.index_quads = most.next_power_of_two();
                    st.index = quad_index(gpu, st.index_quads);
                }
                for &i in &changed {
                    let quads = st.meshes[i].len() as u32 / 4;
                    if quads == 0 {
                        st.blas[i] = None;
                        continue;
                    }
                    st.blas[i] = Some(gpu.device.create_blas(
                        &wgpu::CreateBlasDescriptor {
                            label: None,
                            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                        },
                        wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![stop_sizes(quads)] },
                    ));
                    stop_built.push((i, quads));
                }
            }
            out.stop_blas = stop_built.len();
            out.stop_triangles = self.stops.meshes.iter().map(|m| m.len() as u64 / 2).sum();
            out.stop_cells = self.stops.solid.count() as u64;
            out.stop_ms = t.elapsed().as_secs_f64() * 1e3;
        }
        let mut built = Vec::new();
        for &i in &dirty {
            let s = mesh.slots[i];
            if s.quads == 0 {
                self.chunks[i] = None;
                continue;
            }
            if self.chunks[i].as_ref().is_none_or(|c| c.base != s.base || c.cap < s.quads) {
                let blas = gpu.device.create_blas(
                    &wgpu::CreateBlasDescriptor {
                        label: None,
                        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                    },
                    wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![blas_sizes(s.cap.max(s.quads))] },
                );
                self.chunks[i] = Some(Chunk { blas, base: s.base, cap: s.cap.max(s.quads) });
                out.created += 1;
            }
            built.push((i, s.quads));
            out.triangles += u64::from(s.quads) * 2;
        }
        out.blas = built.len();
        // The TLAS: every chunk with faces, on each lap; terrain mask 1, stopping cells 2.
        let laps = self.side_laps as i32;
        let n = self.chunks.len();
        let mut instances = 0;
        for (lap_i, lap) in (-laps..=laps).enumerate() {
            // Row-major 3x4: the lap's shift in x.
            let t = [1.0, 0.0, 0.0, lap as f32 * self.width as f32, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
            for i in 0..n {
                let terrain = self.chunks[i].as_ref().map(|c| wgpu::TlasInstance::new(&c.blas, t, i as u32, 0x01));
                let stops = self.stops.blas[i].as_ref().map(|b| wgpu::TlasInstance::new(b, t, i as u32, 0x02));
                instances += usize::from(terrain.is_some()) + usize::from(stops.is_some());
                *self.tlas.get_mut_single(lap_i * 2 * n + i).context("TLAS slot")? = terrain;
                *self.tlas.get_mut_single(lap_i * 2 * n + n + i).context("TLAS slot")? = stops;
            }
        }
        out.instances = instances;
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
        let st = &self.stops;
        if let Some(vertices) = &st.vertices {
            entries.extend(stop_built.iter().zip(&stop_sizes).map(|(&(i, _), size)| wgpu::BlasBuildEntry {
                blas: st.blas[i].as_ref().unwrap(),
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: vertices,
                    first_vertex: st.firsts[i],
                    vertex_stride: 12,
                    index_buffer: Some(&st.index),
                    first_index: Some(0),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            }));
        }
        let mut encoder = gpu.encoder("mesh rtx build");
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
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(60)),
        })?;
        self.build_timing.retire();
        gpu.check_alive()?;
        out.gpu_ms = self.build_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        out.wall_ms = started.elapsed().as_secs_f64() * 1e3;
        Ok(out)
    }

    /// Compile the shade passes for each of `suns` not yet compiled, all at once (a cold
    /// ray-query pipeline takes the driver a minute or more): the wall time, s.
    pub fn prepare(&mut self, gpu: &Gpu, mesh: &MeshCore, renderer: &VoxelRenderer, suns: &[MeshSun]) -> Result<f64> {
        let started = Instant::now();
        let (world_layout, _) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        let todo: Vec<MeshSun> = suns.iter().copied().filter(|s| *s != MeshSun::March && !self.shades.contains_key(&(*s, true))).collect();
        let (modules, constants, rt) = (&self.modules, &self.constants, &self.layout);
        let compile = |sun: MeshSun, ms: bool, extra: bool| {
            let outs = if extra { &mesh.pipes.extra_layouts[usize::from(ms)] } else { &mesh.pipes.out_layouts[usize::from(ms)] };
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("mesh rtx shade"),
                bind_group_layouts: &[Some(world_layout), Some(&mesh.pipes.cam_layout), Some(outs), Some(rt)],
                immediate_size: if extra { super::CAP_IMMEDIATES } else { 0 },
            });
            let mut c: Vec<(&str, f64)> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("MR_SUN", match sun {
                MeshSun::HardwareTerrain => 2.0,
                MeshSun::HardwarePlantMarch => 3.0,
                _ => 1.0,
            }));
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("mesh rtx shade"),
                layout: Some(&pl),
                module: &modules[usize::from(ms)],
                entry_point: Some(if extra { "extra" } else { "shade" }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &c,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let built: Vec<_> = std::thread::scope(|scope| {
            let jobs: Vec<_> = todo
                .iter()
                .map(|&s| {
                    let p = [false, true].map(|ms| (scope.spawn(move || compile(s, ms, false)), scope.spawn(move || compile(s, ms, true))));
                    (s, p)
                })
                .collect();
            jobs.into_iter()
                .map(|(s, p)| (s, p.map(|(a, b)| (a.join().unwrap(), b.join().unwrap()))))
                .collect()
        });
        for (s, pipes) in built {
            self.shades.insert((s, true), ShadeOverride { pipes, group: self.group.clone() });
        }
        Ok(started.elapsed().as_secs_f64())
    }

    /// Draw the mesh path's frames with `sun`'s shade passes (with shadows on).
    pub fn set_sun(&mut self, gpu: &Gpu, mesh: &mut MeshCore, renderer: &VoxelRenderer, sun: MeshSun) -> Result<()> {
        if sun == MeshSun::March {
            mesh.rt_shade = None;
            return Ok(());
        }
        self.prepare(gpu, mesh, renderer, &[sun])?;
        let o = &self.shades[&(sun, true)];
        mesh.rt_shade = Some(ShadeOverride { pipes: o.pipes.clone(), group: self.group.clone() });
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
                bind_group_layouts: &[Some(world_layout), Some(&mesh.pipes.cam_layout), Some(&self.probe_layout), Some(&self.layout)],
                immediate_size: 0,
            });
            let mut c: Vec<(&str, f64)> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("MR_PROBE", f64::from(u8::from(hardware))));
            let p = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("mesh rtx probe"),
                layout: Some(&pl),
                module: &self.modules[0],
                entry_point: Some("mrProbe"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &c,
                    ..Default::default()
                },
                cache: None,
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
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(60)),
        })?;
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

#[cfg(test)]
mod tests {
    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn mesh_rtx_shaders_validate() {
        validate(&super::source(true).unwrap());
        validate(&super::source(false).unwrap());
    }
}
