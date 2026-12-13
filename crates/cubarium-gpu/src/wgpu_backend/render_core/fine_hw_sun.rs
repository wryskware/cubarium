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
    FIG_SAMPLES, PLANT_TLAS, cam_layout, compute_pipeline, figure_data_layout, figure_source, layout, module_constants,
    figure_targets, render_pipeline, storage_entry, terrain_ray_source, texture_entry,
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
    pub(super) counted: wgpu::RenderPipeline,
    pub(super) cubes_compute: wgpu::ComputePipeline,
    pub(super) cubes_compute_layout: wgpu::BindGroupLayout,
}

/// Compiled hardware-ray sun pipelines for the figure, fine and live layers.
#[cfg(feature = "rtx")]
#[derive(Clone)]
pub(crate) struct FineHwSun {
    pub(super) figures: wgpu::RenderPipeline,
    pub(super) variants: Option<FigureVariants>,
    pub(super) fine: wgpu::RenderPipeline,
    pub(super) live: wgpu::RenderPipeline,
    pub(super) images: wgpu::BindGroupLayout,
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
}

#[cfg(not(feature = "rtx"))]
pub(in crate::wgpu_backend::render_core) struct FineHw<'a>(std::marker::PhantomData<&'a ()>);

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
            let images = layout(
                gpu,
                "core fine hardware sun images",
                &[
                    texture_entry(16, T::Float { filterable: false }, false),
                    wgpu::BindGroupLayoutEntry {
                        binding: PLANT_TLAS,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                        count: None,
                    },
                ],
            );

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
            let fig_pipe = |label, fs| {
                render_pipeline(
                    gpu,
                    label,
                    &[Some(world_layout), Some(&data), Some(&cam), Some(&images)],
                    32,
                    (&fig_mod, "rcFigVert", &fig_cs_ref),
                    (&fig_mod, fs, &fig_cs_ref),
                    &figure_targets(),
                    true,
                    FIG_SAMPLES,
                )
            };
            let figures = fig_pipe("core animal layer (hardware sun)", "rcFigFrag");
            let variants = if mode.hybrid {
                None
            } else {
                let cube_storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                };
                let cubes_compute_layout = layout(
                    gpu,
                    "core animal hardware sun answers",
                    &[
                        cube_storage(18, false),
                        cube_storage(19, true),
                        wgpu::BindGroupLayoutEntry {
                            binding: PLANT_TLAS,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::AccelerationStructure { vertex_return: false },
                            count: None,
                        },
                    ],
                );
                let counted = fig_pipe("core animal layer (hardware sun, counting)", "rcFigFragCount");
                let cubes_compute = compute_pipeline(
                    gpu,
                    "core animal sun per cube (hardware sun)",
                    &[Some(world_layout), Some(&data), Some(&cam), Some(&cubes_compute_layout)],
                    &fig_mod,
                    "rcFigCubeSun",
                    &fig_cs_ref,
                );
                Some(FigureVariants { counted, cubes_compute, cubes_compute_layout })
            };

            let fine_data = super::super::fine::fine_data_layout(gpu);
            let fine_src = fine_hw_source()?;
            let fine_cs = constants_for(&fine_src)?;
            let fine_cs_ref: Vec<_> = fine_cs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let fine_mod = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine (hardware sun)"),
                source: wgpu::ShaderSource::Wgsl(fine_src.into()),
            });
            let fine = render_pipeline(
                gpu,
                "core fine layer (hardware sun)",
                &[Some(world_layout), Some(&fine_data), Some(&cam), Some(&images)],
                32,
                (&fine_mod, "rcFineVert", &fine_cs_ref),
                (&fine_mod, "rcFineFrag", &fine_cs_ref),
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
