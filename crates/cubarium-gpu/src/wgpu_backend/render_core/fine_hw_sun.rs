//! **FAR-LOOKS: hardware-ray direct sun for fine models, live rigs and body-cube animals.**
//!
//! Composes `rcore_figure.wgsl`, `rcore_fine.wgsl` and `rcore_fine_live.wgsl` with the terrain's
//! hardware sun (`mesh_rtx.wgsl` via [`super::terrain_ray_source`]), binding the mesh TLAS at
//! group 3 binding [`super::PLANT_TLAS`] alongside the occluder (16).
//! The raster hybrid always traces terrain per fragment. Other traced modes opt in with
//! `FineSun::Hardware` and also support counted and per-cube figures. The app warms its
//! plant-march set alongside the mesh pipelines. Other sets build on demand.

#[cfg(feature = "rtx")]
use anyhow::Result;

#[cfg(feature = "rtx")]
use super::super::super::{Gpu, shader::{self, Specialization}, voxel::VoxelRenderer};
#[cfg(feature = "rtx")]
use super::{
    FIG_SAMPLES, PLANT_TLAS, FigureLayer, FigurePath, FigureShader,
    cam_layout, compute_pipeline, figure_data_layout, figure_source, layout, module_constants,
    figure_targets, group, render_pipeline, storage_entry, terrain_ray_source, texture_entry,
};
#[cfg(feature = "rtx")]
use crate::wgpu_backend::render_core::{CorePipelines, FineSun, SunPath};

/// Which `MR_SUN` mode in `mesh_rtx.wgsl` matches `sun` and `spec`:
/// - `2`: terrain only (`HardwareTerrain` or raster hybrid)
/// - `3`: terrain hardware ray + brick-skipping plant march (`HardwarePlantMarch` or `FEED_LIFE`)
/// - `1`: terrain + stop-cell triangles (`Hardware` without `FEED_LIFE`)
#[cfg(feature = "rtx")]
pub(in crate::wgpu_backend::render_core) fn mr_sun_for(spec: [bool; shader::SPEC_IDS], sun: SunPath) -> u32 {
    if matches!(sun, SunPath::HardwareTerrain | SunPath::Raster { terrain_ray: true, .. }) {
        2
    } else if spec[shader::FEED_LIFE] || matches!(sun, SunPath::HardwarePlantMarch) {
        3
    } else {
        1
    }
}

/// Composed WGSL sources with hardware-ray `rcSun` for fine, figure and live passes.
#[cfg(feature = "rtx")]
pub fn fine_hw_source() -> Result<String> {
    terrain_ray_source(&super::super::fine::fine_source()?)
}

#[cfg(feature = "rtx")]
pub fn figure_hw_source() -> Result<String> {
    terrain_ray_source(&figure_source()?)
}

#[cfg(feature = "rtx")]
pub fn live_hw_source() -> Result<String> {
    terrain_ray_source(&super::super::fine_live::live_draw_source()?)
}

/// Raster hybrid and ordinary terrain-only rays both use MR_SUN 2. Only the latter
/// needs the extra figure pipelines, so they keep separate caches.
#[cfg(feature = "rtx")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::wgpu_backend::render_core) struct ReceiverMode {
    pub(in crate::wgpu_backend::render_core) hybrid: bool,
    mr_sun: u32,
}

#[cfg(feature = "rtx")]
impl ReceiverMode {
    pub(in crate::wgpu_backend::render_core) fn for_traced_frame(
        spec: [bool; shader::SPEC_IDS], sun: SunPath, fine: FineSun,
    ) -> Option<Self> {
        let hybrid = matches!(sun, SunPath::Raster { terrain_ray: true, .. });
        (hybrid || fine == FineSun::Hardware).then(|| Self { hybrid, mr_sun: mr_sun_for(spec, sun) })
    }
}

#[cfg(feature = "rtx")]
#[derive(Clone)]
pub(super) struct FigureVariants {
    pub(super) cubes_compute: wgpu::ComputePipeline,
    pub(super) cubes_compute_layout: wgpu::BindGroupLayout,
}

/// Compiled hardware-ray sun pipelines for the figure, fine and live layers.
#[cfg(feature = "rtx")]
#[derive(Clone)]
pub(crate) struct FineHwSun {
    pub(super) figures: std::sync::Arc<FigureLayer>,
    pub(super) variants: Option<FigureVariants>,
    pub(super) fine: wgpu::RenderPipeline,
    pub(super) live: wgpu::RenderPipeline,
    images: wgpu::BindGroupLayout,
    roots: Option<(wgpu::ComputePipeline, wgpu::BindGroupLayout)>,
    mode: ReceiverMode,
    spec_bits: [bool; shader::SPEC_IDS],
    wrap_z: bool,
    world_layout: wgpu::BindGroupLayout,
}

/// Per-frame hardware-ray sun inputs for [`super::Life::record`].
#[cfg(feature = "rtx")]
pub(in crate::wgpu_backend::render_core) struct FineHw<'a> {
    pub(in crate::wgpu_backend::render_core) pipes: &'a FineHwSun,
    pub(in crate::wgpu_backend::render_core) tlas: &'a wgpu::Tlas,
    pub(in crate::wgpu_backend::render_core) epoch: u64,
    pub(in crate::wgpu_backend::render_core) meadow: bool,
}

#[cfg(not(feature = "rtx"))]
pub(in crate::wgpu_backend::render_core) struct FineHw<'a>(std::marker::PhantomData<&'a ()>);

/// The two groups share one answer buffer. Only bindings survive a frame.
#[cfg(feature = "rtx")]
pub(super) struct ReceiverImages {
    key: (u64, u64, bool, u32),
    /// SENSOR: the record bound (the placeholder while the sensor is off).
    sensor: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    pub(super) read: wgpu::BindGroup,
    write: Option<wgpu::BindGroup>,
}

/// At most 2 MiB and 4096 workgroups. One element denotes an inactive binding.
#[cfg(feature = "rtx")]
fn root_columns(w: u32, d: u32) -> u32 {
    w.checked_mul(d).filter(|n| (2..=512 * 512).contains(n)).unwrap_or(1)
}

#[cfg(feature = "rtx")]
impl FineHw<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_roots(
        &self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup,
        camera: &wgpu::BindGroup, depth: &wgpu::TextureView, sensor: (&wgpu::TextureView, &wgpu::Buffer),
        serial: u64, occluded: bool, size: (u32, u32), cached: &mut Option<ReceiverImages>,
    ) {
        let roots = self.pipes.roots.as_ref();
        let cols = if self.meadow && roots.is_some() { root_columns(size.0, size.1) } else { 1 };
        let key = (self.epoch, serial, occluded, cols);
        if cached.as_ref().is_none_or(|g| g.key != key || g.layout != self.pipes.images || g.sensor != *sensor.1) {
            let answers;
            let [terrain, record] = super::sensor_bindings(sensor.0, sensor.1);
            let mut bindings = vec![
                (16, wgpu::BindingResource::TextureView(depth)),
                (PLANT_TLAS, self.tlas.as_binding()),
                terrain, record,
            ];
            let mut write = None;
            if let Some((_, layout)) = roots {
                answers = gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("core meadow sun by column"),
                    size: u64::from(cols) * 8,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                bindings.push((17, answers.as_entire_binding()));
                if cols > 1 {
                    write = Some(group(gpu, "core meadow sun writes", layout, &[
                        (18, answers.as_entire_binding()), (PLANT_TLAS, self.tlas.as_binding()),
                    ]));
                }
            }
            let read = group(gpu, "core fine hardware sun images", &self.pipes.images, &bindings);
            *cached = Some(ReceiverImages { key, sensor: sensor.1.clone(), layout: self.pipes.images.clone(), read, write });
        }
        let images = cached.as_ref().unwrap();
        if let (Some((pipeline, _)), Some(write)) = (roots, &images.write) {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core meadow sun by column"), timestamp_writes: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(2, camera, &[]);
            pass.set_bind_group(3, write, &[]);
            pass.dispatch_workgroups(cols.div_ceil(64), 1, 1);
        }
    }
}

#[cfg(feature = "rtx")]
impl FineHwSun {
    pub(in crate::wgpu_backend::render_core) fn fits(&self, r: &VoxelRenderer, mode: ReceiverMode) -> bool {
        let p = r.params();
        self.mode == mode
            && self.world_layout == *r.world_layout()
            && self.spec_bits == CorePipelines::spec_of(&p)
            && self.wrap_z == p.wrap_z
    }

    /// No world buffers or acceleration structures enter a pipeline. A matching
    /// mesh key suffices, even before a renderer or life pass exists.
    pub(crate) fn compile_plant_march(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        spec: [bool; shader::SPEC_IDS],
        wrap_z: bool,
    ) -> Result<Self> {
        let mode = ReceiverMode { hybrid: false, mr_sun: mr_sun_for(spec, SunPath::HardwarePlantMarch) };
        Self::compile_receivers(gpu, world_layout, spec, wrap_z, mode)
    }

    pub(in crate::wgpu_backend::render_core) fn compile_receivers(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        spec: [bool; shader::SPEC_IDS],
        wrap_z: bool,
        mode: ReceiverMode,
    ) -> Result<Self> {
        crate::pipeline_cache::ray_query_turn(|| Self::build_receivers_now(gpu, world_layout, spec, wrap_z, mode))
    }

    fn build_receivers_now(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        spec_bits: [bool; shader::SPEC_IDS],
        wrap_z: bool,
        mode: ReceiverMode,
    ) -> Result<Self> {
        use wgpu::TextureSampleType as T;
        gpu.validated("core fine hardware sun", || {
            let cam = cam_layout(gpu);
            let data = figure_data_layout(gpu);
            // Specialization 1 is SHADOWS. Keep the hybrid and diagnostic
            // fragment paths on their original shader and bindings.
            let share_roots = !mode.hybrid && spec_bits[1]
                && super::super::figure_why::FigureWhy::get() == super::super::figure_why::FigureWhy::Off;
            let tlas = |visibility| wgpu::BindGroupLayoutEntry {
                binding: PLANT_TLAS,
                visibility,
                ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                count: None,
            };
            let mut entries = vec![
                texture_entry(16, T::Float { filterable: false }, false),
                tlas(wgpu::ShaderStages::FRAGMENT),
            ];
            entries.extend(super::sensor_entries());
            if share_roots {
                entries.push(wgpu::BindGroupLayoutEntry { visibility: wgpu::ShaderStages::FRAGMENT, ..storage_entry(17) });
            }
            let images = layout(gpu, "core fine hardware sun images", &entries);
            let compute_storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };

            let constants_for = |source: &str| -> Result<Vec<(String, f64)>> {
                let mut cs = module_constants(source, Specialization(spec_bits), wrap_z)?;
                cs.retain(|(k, _)| k != "MR_SUN");
                cs.push(("MR_SUN".to_owned(), f64::from(mode.mr_sun)));
                Ok(cs)
            };

            let fig_src = figure_hw_source()?;
            let fig_cs = constants_for(&fig_src)?;
            let fig_cs_ref: Vec<_> = fig_cs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let fig_mod = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core animals (hardware sun)"),
                source: wgpu::ShaderSource::Wgsl(fig_src.into()),
            });
            let figures = FigureShader {
                path: FigurePath::Hardware,
                module: fig_mod.clone(),
                layouts: [world_layout.clone(), data.clone(), cam.clone(), images.clone()],
                constants: fig_cs.clone(),
            }.warm(gpu);
            let variants = if mode.hybrid {
                None
            } else {
                let cubes_compute_layout = layout(
                    gpu,
                    "core animal hardware sun answers",
                    &[
                        compute_storage(18, false),
                        compute_storage(19, true),
                        tlas(wgpu::ShaderStages::COMPUTE),
                    ],
                );
                let cubes_compute = compute_pipeline(
                    gpu,
                    "core animal sun per cube (hardware sun)",
                    &[Some(world_layout), Some(&data), Some(&cam), Some(&cubes_compute_layout)],
                    &fig_mod,
                    "rcFigCubeSun",
                    &fig_cs_ref,
                );
                Some(FigureVariants { cubes_compute, cubes_compute_layout })
            };

            let fine_data = super::super::fine::fine_data_layout(gpu);
            let fine_src = fine_hw_source()?;
            let fine_cs = constants_for(&fine_src)?;
            let fine_cs_ref: Vec<_> = fine_cs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let fine_mod = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine (hardware sun)"),
                source: wgpu::ShaderSource::Wgsl(fine_src.into()),
            });
            let roots = share_roots.then(|| {
                let writes = layout(gpu, "core meadow sun answers", &[
                    compute_storage(18, false), tlas(wgpu::ShaderStages::COMPUTE),
                ]);
                let pipeline = compute_pipeline(
                    gpu, "core meadow sun by column",
                    &[Some(world_layout), None, Some(&cam), Some(&writes)],
                    &fine_mod, "rcFineRootSun", &fine_cs_ref,
                );
                (pipeline, writes)
            });
            let fragment = if share_roots { "rcFineRootFrag" } else { "rcFineFrag" };
            let fine = render_pipeline(
                gpu,
                "core fine layer (hardware sun)",
                &[Some(world_layout), Some(&fine_data), Some(&cam), Some(&images)],
                32,
                (&fine_mod, "rcFineVert", &fine_cs_ref),
                (&fine_mod, fragment, &fine_cs_ref),
                &figure_targets(),
                true,
                FIG_SAMPLES,
            );

            let live_data = layout(gpu, "live draw data", &[storage_entry(0), storage_entry(1)]);
            let live_src = live_hw_source()?;
            let live_cs = constants_for(&live_src)?;
            let live_cs_ref: Vec<_> = live_cs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let live_mod = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core live (hardware sun)"),
                source: wgpu::ShaderSource::Wgsl(live_src.into()),
            });
            let live = render_pipeline(
                gpu,
                "core live layer (hardware sun)",
                &[Some(world_layout), Some(&live_data), Some(&cam), Some(&images)],
                32,
                (&live_mod, "rcLiveVert", &live_cs_ref),
                (&live_mod, "rcLiveFrag", &live_cs_ref),
                &figure_targets(),
                true,
                FIG_SAMPLES,
            );

            Ok(Self {
                figures,
                variants,
                fine,
                live,
                images,
                roots,
                mode,
                spec_bits,
                wrap_z,
                world_layout: world_layout.clone(),
            })
        })
    }
}

#[cfg(all(test, feature = "rtx"))]
mod tests {
    use super::*;

    fn validate(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    #[test]
    fn meadow_sun_never_dispatches_an_oversized_or_overflowed_table() {
        assert_eq!(root_columns(31, 17), 527);
        assert_eq!(root_columns(512, 512), 512 * 512);
        assert_eq!(root_columns(512, 513), 1);
        assert_eq!(root_columns(65537, 65536), 1);
        assert_eq!(root_columns(0, 10), 1);
    }

    #[test]
    fn mr_sun_matches_terrain_sun_path() {
        let mut spec = [false; shader::SPEC_IDS];
        assert_eq!(mr_sun_for(spec, SunPath::Hardware), 1);
        assert_eq!(mr_sun_for(spec, SunPath::HardwareTerrain), 2);
        assert_eq!(mr_sun_for(spec, SunPath::HardwarePlantMarch), 3);
        spec[shader::FEED_LIFE] = true;
        assert_eq!(mr_sun_for(spec, SunPath::Hardware), 3);
        assert_eq!(mr_sun_for(spec, SunPath::HardwareTerrain), 2);
    }

    #[test]
    fn hybrid_receivers_take_precedence_and_keep_their_own_pipeline_set() {
        let spec = [true; shader::SPEC_IDS];
        let hybrid = SunPath::Raster { terrain_ray: true, coarse: false, small: false, draw_only: false };
        for fine in [FineSun::March, FineSun::Hardware] {
            assert_eq!(ReceiverMode::for_traced_frame(spec, hybrid, fine), Some(ReceiverMode { hybrid: true, mr_sun: 2 }));
        }
        assert_eq!(ReceiverMode::for_traced_frame(spec, SunPath::HardwareTerrain, FineSun::March), None);
        assert_eq!(ReceiverMode::for_traced_frame(spec, SunPath::HardwareTerrain, FineSun::Hardware),
            Some(ReceiverMode { hybrid: false, mr_sun: 2 }));
    }

    #[test]
    fn hardware_sun_fine_figure_and_live_shaders_validate() {
        for (name, src) in [
            ("fine", fine_hw_source().unwrap()),
            ("figure", figure_hw_source().unwrap()),
            ("live", live_hw_source().unwrap()),
        ] {
            validate(&src);
            shader::assert_wrap_specialises(&src);
            assert!(src.contains("fn rcSunMarch("), "{name}: software march renamed");
            assert!(src.contains("fn rcSun("), "{name}: hardware rcSun present");
        }
    }
}
