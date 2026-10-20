//! RTX-TRIAL (Wrysk, 2026-10-20: "could we try using nvidia RTX accelleration??"): the render
//! core's rays traced by the RTX cores through wgpu's experimental ray queries, beside its
//! brick march, switchable per ray type for the bake-off. Headless, on the trial's own
//! device ([`crate::Gpu::open_ray_query_trial`]); built only with the `rtx` feature.
//!
//! - **Acceleration structures**: one BLAS a 16^3 chunk holding its non-empty 4^3 bricks as
//!   AABBs (wgpu 30 takes AABBs or triangles; a brick box is one AABB, where triangles would
//!   be twelve), read back from the core's brick hierarchy; a TLAS over the chunks. A
//!   [`TileBox`] dirty list rebuilds the chunks under it and the TLAS ([`RtxTrial::update_tiles`]).
//! - **Passes**: `shaders/rcore_rtx.wgsl` appended to the core's shader, its `rcFirst` and
//!   `rcSun` renamed to the march versions, so the shading is the core's own; one pipeline
//!   pair per choice of ways ([`RtxTrial::set_modes`]) replaces the core's primary and refine.
//! - **AO probe**: rays the core does not cast (its AO is a crease lookup), timed for the
//!   hybrid's estimate and never drawn ([`RtxTrial::ao_probe`]).
#![forbid(unsafe_code)]

use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::super::Gpu;
use super::super::shader::Specialization;
use super::super::timing::Timing;
use super::super::voxel::VoxelRenderer;
use super::{CS, PassOverride, RenderCore, TileBox, compute, entry, group, layout, storage, uniform};

const RTX: &str = include_str!("../../../shaders/rcore_rtx.wgsl");
const BOX_BYTES: u64 = 32;
const BRICKS_A_CHUNK: u32 = 64;
const IDENTITY: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// How a ray type finds its cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rays {
    /// The core's brick march (`rcore.wgsl`).
    March,
    /// A hardware ray query over the bricks, then the core's DDA inside each brick met.
    Hardware,
}

/// The sun ray: either way, or not cast (timing only: every face sunlit).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SunRays {
    March,
    Hardware,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RayModes {
    pub primary: Rays,
    pub sun: SunRays,
}

/// What a build or rebuild cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildStats {
    pub chunks: usize,
    /// Chunks holding a brick, and the bricks (AABBs) in them.
    pub filled: usize,
    pub bricks: usize,
    /// Wall time reading the bricks back and packing the boxes, ms.
    pub read_ms: f64,
    /// GPU time of the BLAS and TLAS builds, ms.
    pub gpu_ms: f64,
    /// Wall time of the whole rebuild, ms.
    pub wall_ms: f64,
}

/// The trial's WGSL: `voxel.wgsl` and its imports, `rcore.wgsl` with its two walks renamed,
/// then `rcore_rtx.wgsl`.
pub fn source() -> Result<String> {
    let core = super::strip_imports(include_str!("../../../shaders/rcore.wgsl"));
    let mut renamed = core.clone();
    for (from, to) in [("fn rcFirst(", "fn rcFirstMarch("), ("fn rcSun(", "fn rcSunMarch(")] {
        ensure!(renamed.matches(from).count() == 1, "rcore.wgsl: expected one `{from}`");
        renamed = renamed.replace(from, to);
    }
    Ok(format!(
        "enable wgpu_ray_query;\n{}\n{}\n{}\n{}",
        super::super::shader::compose("voxel.wgsl")?,
        renamed,
        // The core's water helpers (`rcWaterSetup` and the rest) live beside it since WATER-RASTER.
        super::strip_imports(include_str!("../../../shaders/rcore_water.wgsl")),
        RTX
    ))
}

/// How the visibility probe ([`RtxTrial::vis_probe`]) finds terrain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Vis {
    March,
    Aabbs,
    Triangles,
}

struct Triangles {
    _tlas: wgpu::Tlas,
    _blas: Vec<wgpu::Blas>,
    _vertices: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
}

pub struct RtxTrial {
    dims1: (u32, u32, u32),
    chunks: (u32, u32, u32),
    blas: Vec<Option<wgpu::Blas>>,
    counts: Vec<u32>,
    boxes_cpu: Vec<u8>,
    tlas: wgpu::Tlas,
    boxes: wgpu::Buffer,
    opts: wgpu::Buffer,
    shader: wgpu::ShaderModule,
    constants: Vec<(String, f64)>,
    layouts: [wgpu::BindGroupLayout; 4],
    passes: std::collections::HashMap<RayModes, (wgpu::ComputePipeline, wgpu::ComputePipeline)>,
    group: wgpu::BindGroup,
    ao: [wgpu::ComputePipeline; 2],
    ao_layout: wgpu::BindGroupLayout,
    ao_target: Option<((u32, u32), wgpu::Texture, wgpu::BindGroup)>,
    rt_layout: Option<wgpu::BindGroupLayout>,
    tris: Option<Triangles>,
    vis: std::collections::HashMap<Vis, wgpu::ComputePipeline>,
    build_timing: Timing,
    ao_timing: Timing,
}

impl RtxTrial {
    /// The trial for `core` (drawn from `renderer`'s world): its pipelines, and the
    /// acceleration structures built from the core's bricks.
    pub fn new(gpu: &Gpu, core: &RenderCore, renderer: &VoxelRenderer) -> Result<(Self, BuildStats)> {
        ensure!(
            gpu.device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY),
            "the RTX trial needs its own device (Gpu::open_ray_query_trial)"
        );
        let p = renderer.params();
        let (world_layout, _) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        let source = source()?;
        let module = naga::front::wgsl::parse_str(&source)
            .map_err(|e| anyhow::anyhow!("rcore_rtx.wgsl: {}", e.emit_to_string(&source)))?;
        let mut spec = Specialization([false; 12]);
        for (i, &v) in p.effects.spec_constants(p.lit).iter().enumerate() {
            spec.0[i] = v != 0;
        }
        spec.0[11] = true;
        let constants = super::super::shader::constants(&module, spec);
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("render core rtx"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let rt_layout = layout(gpu, "core rtx", &[
            entry(0, wgpu::BindingType::AccelerationStructure { vertex_return: false }, CS),
            entry(1, wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            }, CS),
            entry(2, uniform(false), CS),
        ]);
        let ao_layout = layout(gpu, "core rtx ao probe", &[
            entry(8, super::sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), CS),
            entry(9, storage(wgpu::TextureFormat::R32Float, wgpu::TextureViewDimension::D2), CS),
        ]);
        let ao = [Rays::March, Rays::Hardware].map(|how| {
            let mut c: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("RT_AO", f64::from((how == Rays::Hardware) as u32)));
            compute(gpu, "core rtx ao probe", &shader, "aoProbe",
                &[Some(world_layout), Some(&core.cam_layout), Some(&ao_layout), Some(&rt_layout)], &c)
        });

        let dims1 = core.bricks.dims1;
        let chunks = (dims1.0.div_ceil(4), dims1.1.div_ceil(4), dims1.2.div_ceil(4));
        let n = (chunks.0 * chunks.1 * chunks.2) as usize;
        ensure!((n as u64) * u64::from(BRICKS_A_CHUNK) < 1 << 24, "the box index rides in 24 bits of instance data");
        let boxes = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core rtx boxes"),
            size: n as u64 * u64::from(BRICKS_A_CHUNK) * BOX_BYTES,
            usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let opts = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core rtx modes"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tlas = gpu.device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("core rtx chunks"),
            max_instances: n as u32,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        let mut trial = Self {
            dims1,
            chunks,
            blas: (0..n).map(|_| None).collect(),
            counts: vec![0; n],
            boxes_cpu: vec![0; n * (BRICKS_A_CHUNK as usize) * BOX_BYTES as usize],
            tlas,
            boxes,
            opts,
            shader,
            constants,
            layouts: [world_layout.clone(), core.cam_layout.clone(), core.primary_layout.clone(), core.refine_layout.clone()],
            passes: Default::default(),
            // Placeholder until the TLAS is built (a group may not hold an unbuilt TLAS).
            group: group(gpu, "core rtx placeholder", &layout(gpu, "empty", &[]), &[]),
            ao,
            ao_layout,
            ao_target: None,
            rt_layout: None,
            tris: None,
            vis: Default::default(),
            build_timing: Timing::default(),
            ao_timing: Timing::default(),
        };
        trial.write_opts(gpu, 0, 0.0);
        let stats = trial.rebuild(gpu, core, &[(0..chunks.0, 0..chunks.2)])?;
        trial.group = group(gpu, "core rtx", &rt_layout, &[
            (0, trial.tlas.as_binding()),
            (1, trial.boxes.as_entire_binding()),
            (2, trial.opts.as_entire_binding()),
        ]);
        trial.rt_layout = Some(rt_layout);
        gpu.check_alive()?;
        Ok((trial, stats))
    }

    /// Compile the pipelines for each of `modes` not yet compiled, all at once (a hardware
    /// sun ray's pipeline takes the driver a minute or more cold): the wall time, s.
    pub fn prepare(&mut self, gpu: &Gpu, modes: &[RayModes]) -> f64 {
        let started = Instant::now();
        let todo: Vec<RayModes> = modes.iter().copied().filter(|m| !self.passes.contains_key(m)).collect();
        let [world, cam, prim, refi] = &self.layouts;
        let rt = self.rt_layout.as_ref().unwrap();
        let (shader, constants) = (&self.shader, &self.constants);
        let compile = |modes: RayModes, refine: bool| {
            let mut c: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("RT_PRIMARY", f64::from((modes.primary == Rays::Hardware) as u32)));
            c.push(("RT_SUN", match modes.sun {
                SunRays::March => 0.0,
                SunRays::Hardware => 1.0,
                SunRays::Off => 2.0,
            }));
            let (label, entry, outputs) = if refine { ("core rtx refine", "refine", refi) } else { ("core rtx primary", "primary", prim) };
            compute(gpu, label, shader, entry, &[Some(world), Some(cam), Some(outputs), Some(rt)], &c)
        };
        let built: Vec<_> = std::thread::scope(|scope| {
            let jobs: Vec<_> = todo
                .iter()
                .map(|&m| (m, scope.spawn(move || compile(m, false)), scope.spawn(move || compile(m, true))))
                .collect();
            jobs.into_iter().map(|(m, p, r)| (m, p.join().unwrap(), r.join().unwrap())).collect()
        });
        for (m, p, r) in built {
            self.passes.insert(m, (p, r));
        }
        started.elapsed().as_secs_f64()
    }

    /// Draw the core's frames with the trial's passes, each ray type the way `modes` says.
    pub fn set_modes(&mut self, gpu: &Gpu, core: &mut RenderCore, modes: RayModes) {
        self.prepare(gpu, &[modes]);
        let (primary, refine) = &self.passes[&modes];
        core.pass_override = Some(PassOverride { primary: primary.clone(), refine: refine.clone(), group: self.group.clone() });
    }

    /// Give the core its own passes back.
    pub fn remove(&self, core: &mut RenderCore) {
        core.pass_override = None;
    }

    fn write_opts(&self, gpu: &Gpu, ao_rays: u32, ao_len: f32) {
        let words = [0, 0, ao_rays, 0u32];
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.extend([ao_len, 0.0, 0.0, 0.0].iter().flat_map(|x| x.to_le_bytes()));
        gpu.queue.write_buffer(&self.opts, 0, &bytes);
    }

    /// Bytes of GPU memory wgpu counts for acceleration structures (the `counters` feature).
    pub fn memory(gpu: &Gpu) -> Option<isize> {
        let c = gpu.device.get_internal_counters();
        let m = c.hal.acceleration_structure_memory.read();
        (m != 0).then_some(m)
    }

    /// The boxes' buffer, bytes, and how many bricks are in it now.
    pub fn boxes(&self) -> (u64, usize) {
        (self.boxes.size(), self.counts.iter().map(|&c| c as usize).sum())
    }

    /// Rebuild every chunk's BLAS and the TLAS from the core's bricks.
    pub fn rebuild_all(&mut self, gpu: &Gpu, core: &RenderCore) -> Result<BuildStats> {
        let (cx, _, cz) = self.chunks;
        self.rebuild(gpu, core, &[(0..cx, 0..cz)])
    }

    /// Rebuild the chunks under `tiles` (the core's dirty list, after its own
    /// [`RenderCore::update_tiles`]) and the TLAS over them.
    pub fn update_tiles(&mut self, gpu: &Gpu, core: &RenderCore, tiles: &[TileBox]) -> Result<BuildStats> {
        let (w, _, d) = core.world_size;
        let mut regions = Vec::new();
        for tile in tiles {
            let (z0, z1) = (tile.z.start.min(d), tile.z.end.min(d));
            if z0 >= z1 || tile.x.start >= tile.x.end {
                continue;
            }
            let (x0, x1) = (tile.x.start % w, tile.x.start % w + (tile.x.end - tile.x.start).min(w));
            let spans = if x1 <= w { vec![(x0, x1)] } else { vec![(x0, w), (0, x1 - w)] };
            for (a, b) in spans {
                regions.push((a / 16..b.div_ceil(16).min(self.chunks.0), z0 / 16..z1.div_ceil(16).min(self.chunks.2)));
            }
        }
        self.rebuild(gpu, core, &regions)
    }

    /// Read back the bricks of each region (chunk columns, every level), pack their boxes,
    /// and build those chunks' BLASes and the TLAS.
    fn rebuild(&mut self, gpu: &Gpu, core: &RenderCore, regions: &[(std::ops::Range<u32>, std::ops::Range<u32>)]) -> Result<BuildStats> {
        let started = Instant::now();
        let mut stats = BuildStats::default();
        let (cw, ch, _) = self.chunks;
        let (w, h, d) = core.world_size;
        let mut touched = Vec::new();
        for (cx, cz) in regions {
            if cx.is_empty() || cz.is_empty() {
                continue;
            }
            let origin = (cx.start * 4, 0, cz.start * 4);
            let end = ((cx.end * 4).min(self.dims1.0), self.dims1.1, (cz.end * 4).min(self.dims1.2));
            let size = (end.0 - origin.0, end.1, end.2 - origin.2);
            let bits = read_bricks(gpu, &core.bricks.l1.texture, origin, size)?;
            for z in cz.clone() {
                for y in 0..ch {
                    for x in cx.clone() {
                        let i = ((z * ch + y) * cw + x) as usize;
                        let mut n = 0u32;
                        let at = i * (BRICKS_A_CHUNK as usize) * BOX_BYTES as usize;
                        for bz in z * 4..(z * 4 + 4).min(end.2) {
                            for by in y * 4..(y * 4 + 4).min(end.1) {
                                for bx in x * 4..(x * 4 + 4).min(end.0) {
                                    let k = ((bz - origin.2) * size.1 + by) * size.0 + (bx - origin.0);
                                    if bits[k as usize] == 0 {
                                        continue;
                                    }
                                    let lo = [bx * 4, by * 4, bz * 4];
                                    let hi = [(bx * 4 + 4).min(w), (by * 4 + 4).min(h), (bz * 4 + 4).min(d)];
                                    let o = at + n as usize * BOX_BYTES as usize;
                                    let vals = [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]].map(|v| v as f32);
                                    for (j, v) in vals.iter().chain([0.0f32, 0.0].iter()).enumerate() {
                                        self.boxes_cpu[o + 4 * j..o + 4 * j + 4].copy_from_slice(&v.to_le_bytes());
                                    }
                                    n += 1;
                                }
                            }
                        }
                        self.counts[i] = n;
                        touched.push(i);
                    }
                }
            }
        }
        touched.sort_unstable();
        touched.dedup();
        // The boxes: one write of the span the touched chunks cover.
        if let (Some(&lo), Some(&hi)) = (touched.iter().min(), touched.iter().max()) {
            let unit = (BRICKS_A_CHUNK as u64 * BOX_BYTES) as usize;
            gpu.queue.write_buffer(&self.boxes, (lo * unit) as u64, &self.boxes_cpu[lo * unit..(hi + 1) * unit]);
        }
        stats.read_ms = started.elapsed().as_secs_f64() * 1e3;
        stats.chunks = touched.len();
        for &i in &touched {
            if self.counts[i] > 0 && self.blas[i].is_none() {
                self.blas[i] = Some(gpu.device.create_blas(
                    &wgpu::CreateBlasDescriptor {
                        label: None,
                        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                    },
                    wgpu::BlasGeometrySizeDescriptors::AABBs {
                        descriptors: vec![wgpu::BlasAABBGeometrySizeDescriptor {
                            primitive_count: BRICKS_A_CHUNK,
                            flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
                        }],
                    },
                ));
            }
            let instance = match (&self.blas[i], self.counts[i]) {
                (Some(b), n) if n > 0 => Some(wgpu::TlasInstance::new(b, IDENTITY, i as u32 * BRICKS_A_CHUNK, 0xFF)),
                _ => None,
            };
            *self.tlas.get_mut_single(i).context("TLAS slot")? = instance;
        }
        let sizes: Vec<_> = touched
            .iter()
            .map(|&i| wgpu::BlasAABBGeometrySizeDescriptor {
                primitive_count: self.counts[i],
                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
            })
            .collect();
        let entries: Vec<_> = touched
            .iter()
            .zip(&sizes)
            .filter(|&(&i, _)| self.counts[i] > 0)
            .map(|(&i, size)| wgpu::BlasBuildEntry {
                blas: self.blas[i].as_ref().unwrap(),
                geometry: wgpu::BlasGeometries::AabbGeometries(vec![wgpu::BlasAabbGeometry {
                    size,
                    stride: BOX_BYTES,
                    aabb_buffer: &self.boxes,
                    primitive_offset: (i as u64 * u64::from(BRICKS_A_CHUNK) * BOX_BYTES) as u32,
                }]),
            })
            .collect();
        let mut encoder = gpu.encoder("core rtx build");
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
        stats.gpu_ms = self.build_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        stats.filled = self.counts.iter().filter(|&&c| c > 0).count();
        stats.bricks = self.counts.iter().map(|&c| c as usize).sum();
        stats.wall_ms = started.elapsed().as_secs_f64() * 1e3;
        Ok(stats)
    }

    /// Cast `rays` AO probe rays of `length` voxels a pixel off the surface the core's last
    /// frame met, the march's way or the hardware's: its GPU time, ms, and the mean open
    /// share (a check both ways agree).
    pub fn ao_probe(&mut self, gpu: &Gpu, core: &RenderCore, renderer: &VoxelRenderer, rays: u32, length: f32, how: Rays) -> Result<(f64, f64)> {
        self.ensure_ao_target(gpu, core)?;
        let size = self.ao_target.as_ref().unwrap().0;
        let (_, world) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        self.write_opts(gpu, rays, length);
        let (_, tex, g) = self.ao_target.as_ref().unwrap();
        let mut encoder = gpu.encoder("core rtx ao probe");
        let timing = self.ao_timing.begin(gpu, 2);
        if let Some(f) = &timing {
            f.stamp(&mut encoder, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core rtx ao probe"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.ao[(how == Rays::Hardware) as usize]);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &core.cam_group, &[]);
            pass.set_bind_group(2, g, &[]);
            pass.set_bind_group(3, &self.group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        if let Some(f) = timing {
            f.stamp(&mut encoder, 1);
            self.ao_timing.finish(&mut encoder, f);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(60)),
        })?;
        self.ao_timing.retire();
        gpu.check_alive()?;
        let ms = self.ao_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        let open = read_r32f(gpu, tex)?;
        let mean = open.iter().map(|&v| f64::from(v)).sum::<f64>() / open.len().max(1) as f64;
        Ok((ms, mean))
    }

    /// The visibility probe's triangles: each chunk's terrain faces (three vertices a
    /// triangle, voxels, the ring's first lap), one BLAS a chunk and a TLAS over them. Its
    /// build stats (`bricks` counts triangles).
    pub fn set_triangles(&mut self, gpu: &Gpu, chunks: &[Vec<[f32; 3]>]) -> Result<BuildStats> {
        let started = Instant::now();
        let total: usize = chunks.iter().map(|c| c.len()).sum();
        ensure!(total > 0, "no triangles");
        let bytes: Vec<u8> = chunks.iter().flatten().flat_map(|v| v.iter().flat_map(|x| x.to_le_bytes())).collect();
        let vertices = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core rtx triangles"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::BLAS_INPUT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&vertices, 0, &bytes);
        let mut tlas = gpu.device.create_tlas(&wgpu::CreateTlasDescriptor {
            label: Some("core rtx triangle chunks"),
            max_instances: chunks.len() as u32,
            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        });
        let mut sizes = Vec::new();
        let mut firsts = Vec::new();
        let mut blas = Vec::new();
        let mut first = 0u32;
        for (i, c) in chunks.iter().enumerate() {
            if c.is_empty() {
                continue;
            }
            let size = wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count: c.len() as u32,
                index_format: None,
                index_count: None,
                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
            };
            let b = gpu.device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: None,
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles { descriptors: vec![size.clone()] },
            );
            *tlas.get_mut_single(i).context("TLAS slot")? = Some(wgpu::TlasInstance::new(&b, IDENTITY, 0, 0xFF));
            sizes.push(size);
            firsts.push(first);
            blas.push(b);
            first += c.len() as u32;
        }
        let entries: Vec<_> = blas
            .iter()
            .zip(&sizes)
            .zip(&firsts)
            .map(|((b, size), &first)| wgpu::BlasBuildEntry {
                blas: b,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: &vertices,
                    first_vertex: first,
                    vertex_stride: 12,
                    index_buffer: None,
                    first_index: None,
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            })
            .collect();
        let mut encoder = gpu.encoder("core rtx triangle build");
        let timing = self.build_timing.begin(gpu, 2);
        if let Some(t) = &timing {
            t.stamp(&mut encoder, 0);
        }
        encoder.build_acceleration_structures(entries.iter(), std::iter::once(&tlas));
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
        let gpu_ms = self.build_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        let as_entry = |b| entry(b, wgpu::BindingType::AccelerationStructure { vertex_return: false }, CS);
        let layout = layout(gpu, "core rtx vis", &[
            as_entry(0),
            entry(1, wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            }, CS),
            entry(2, uniform(false), CS),
            as_entry(3),
        ]);
        let group = group(gpu, "core rtx vis", &layout, &[
            (0, self.tlas.as_binding()),
            (1, self.boxes.as_entire_binding()),
            (2, self.opts.as_entire_binding()),
            (3, tlas.as_binding()),
        ]);
        self.tris = Some(Triangles { _tlas: tlas, _blas: blas, _vertices: vertices, layout, group });
        self.vis.clear();
        Ok(BuildStats {
            chunks: chunks.len(),
            filled: firsts.len(),
            bricks: total / 3,
            read_ms: 0.0,
            gpu_ms,
            wall_ms: started.elapsed().as_secs_f64() * 1e3,
        })
    }

    /// The visibility probe over the surface of the core's last frame's view: one camera ray a
    /// pixel to the terrain, the sun ray from its hit when `sun`, and `ao_rays` AO rays of
    /// `ao_len` voxels, found by `how`. Its GPU time, ms, and the mean of found + sun + open
    /// AO share (the ways agree on it but for the triangles' plants: they hold terrain alone).
    pub fn vis_probe(&mut self, gpu: &Gpu, core: &RenderCore, renderer: &VoxelRenderer, how: Vis, sun: bool, ao_rays: u32, ao_len: f32) -> Result<(f64, f64)> {
        self.ensure_ao_target(gpu, core)?;
        let tris = self.tris.as_ref().context("set_triangles first")?;
        if !self.vis.contains_key(&how) {
            let mut c: Vec<_> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            c.push(("RT_VIS", match how {
                Vis::March => 0.0,
                Vis::Aabbs => 1.0,
                Vis::Triangles => 2.0,
            }));
            let [world, cam, _, _] = &self.layouts;
            let p = compute(gpu, "core rtx vis probe", &self.shader, "visProbe",
                &[Some(world), Some(cam), Some(&self.ao_layout), Some(&tris.layout)], &c);
            self.vis.insert(how, p);
        }
        let (_, world) = renderer.world_inputs().context("the renderer has not finished a frame yet")?;
        let words = [0u32, sun as u32, ao_rays, 0];
        let mut bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        bytes.extend([ao_len, 0.0, 0.0, 0.0].iter().flat_map(|x| x.to_le_bytes()));
        gpu.queue.write_buffer(&self.opts, 0, &bytes);
        let (size, tex, g) = self.ao_target.as_ref().unwrap();
        let mut encoder = gpu.encoder("core rtx vis probe");
        let timing = self.ao_timing.begin(gpu, 2);
        if let Some(f) = &timing {
            f.stamp(&mut encoder, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core rtx vis probe"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.vis[&how]);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &core.cam_group, &[]);
            pass.set_bind_group(2, g, &[]);
            pass.set_bind_group(3, &tris.group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        if let Some(f) = timing {
            f.stamp(&mut encoder, 1);
            self.ao_timing.finish(&mut encoder, f);
        }
        let submission = gpu.queue.submit([encoder.finish()]);
        gpu.device.poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(60)),
        })?;
        self.ao_timing.retire();
        gpu.check_alive()?;
        let ms = self.ao_timing.stamps().map_or(f64::NAN, |t| {
            t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6
        });
        let out = read_r32f(gpu, tex)?;
        let mean = out.iter().map(|&v| f64::from(v)).sum::<f64>() / out.len().max(1) as f64;
        Ok((ms, mean))
    }

    fn ensure_ao_target(&mut self, gpu: &Gpu, core: &RenderCore) -> Result<()> {
        let t = core.targets.as_ref().context("nothing drawn yet")?;
        let size = t.size;
        if self.ao_target.as_ref().is_none_or(|(s, _, _)| *s != size) {
            let tex = gpu.texture(
                "core rtx ao probe",
                wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                wgpu::TextureDimension::D2,
                wgpu::TextureFormat::R32Float,
                wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            );
            let view = tex.create_view(&Default::default());
            let g = group(gpu, "core rtx ao probe", &self.ao_layout, &[
                (8, wgpu::BindingResource::TextureView(&t.surface.view)),
                (9, wgpu::BindingResource::TextureView(&view)),
            ]);
            self.ao_target = Some((size, tex, g));
        }
        Ok(())
    }
}

/// A box of the 4^3 brick texture read back (x fastest, then y, then z).
fn read_bricks(gpu: &Gpu, l1: &wgpu::Texture, origin: (u32, u32, u32), size: (u32, u32, u32)) -> Result<Vec<u32>> {
    let row = (u64::from(size.0) * 4).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core rtx brick readback"),
        size: row * u64::from(size.1) * u64::from(size.2),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("core rtx brick readback");
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: l1,
            mip_level: 0,
            origin: wgpu::Origin3d { x: origin.0, y: origin.1, z: origin.2 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: Some(size.1),
            },
        },
        wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: size.2 },
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(std::time::Duration::from_secs(10)),
    })?;
    let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("brick readback: {e:?}"))?;
    let mut out = Vec::with_capacity((size.0 * size.1 * size.2) as usize);
    for z in 0..size.2 as usize {
        for y in 0..size.1 as usize {
            let at = (z * size.1 as usize + y) * row as usize;
            for x in 0..size.0 as usize {
                out.push(u32::from_le_bytes(bytes[at + 4 * x..at + 4 * x + 4].try_into().unwrap()));
            }
        }
    }
    drop(bytes);
    buffer.unmap();
    Ok(out)
}

fn read_r32f(gpu: &Gpu, tex: &wgpu::Texture) -> Result<Vec<f32>> {
    let (w, h) = (tex.width(), tex.height());
    let row = (u64::from(w) * 4).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core rtx ao readback"),
        size: row * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("core rtx ao readback");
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
    gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(std::time::Duration::from_secs(10)),
    })?;
    let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("ao readback: {e:?}"))?;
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
    #[test]
    fn rtx_shader_validates() {
        let source = super::source().unwrap();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    }
}
