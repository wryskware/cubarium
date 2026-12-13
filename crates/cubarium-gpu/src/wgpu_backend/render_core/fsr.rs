//! Standalone FSR 3.1 upscaler, on the renderer's existing wgpu device.
use std::{cell::RefCell, rc::Rc};

use anyhow::{Result, anyhow, ensure};
use sp_fidelity::{fsr3upscaler::*, types::*};
use sp_fidelity_wgpu::{FfxWgpuBackend, ffx_get_interface_wgpu};

fn sdk<T>(result: Result<T, i32>) -> Result<T> {
    result.map_err(|code| anyhow!("FSR 3.1 error {code:#x}"))
}

pub struct Upscaler {
    backend: Rc<RefCell<FfxWgpuBackend>>,
    context: FfxFsr3UpscalerContext,
    shared: Vec<(wgpu::Texture, FfxCreateResourceDescription<'static>)>,
    render: FfxDimensions2D,
    output: FfxDimensions2D,
}

pub struct Frame<T> {
    pub colour: T,
    /// Standard device Z (near=0, far=1).
    pub depth: T,
    /// Centred previous UV minus current UV.
    pub motion: T,
    pub reactive: T,
    pub output: T,
    pub jitter: [f32; 2],
    pub reset: bool,
    pub near: f32,
    pub far: f32,
    pub fov_y: f32,
    pub delta_ms: f32,
    pub meters_per_unit: f32,
    pub sharpness: Option<f32>,
}

impl Upscaler {
    pub fn new(device: &wgpu::Device, render: (u32, u32), output: (u32, u32)) -> Result<Self> {
        ensure!(
            device
                .features()
                .contains(sp_fidelity_wgpu::core_required_features()),
            "FSR requires FLOAT32_FILTERABLE"
        );
        ensure!(
            device.limits().max_storage_textures_per_shader_stage >= 6,
            "FSR requires six storage textures per stage"
        );
        let (backend, interface) = ffx_get_interface_wgpu(device);
        let dims = |(width, height)| FfxDimensions2D { width, height };
        let mut context = FfxFsr3UpscalerContext::default();
        sdk(ffx_fsr3_upscaler_context_create(
            &mut context,
            &FfxFsr3UpscalerContextDescription {
                flags: FFX_FSR3UPSCALER_ENABLE_HIGH_DYNAMIC_RANGE
                    | FFX_FSR3UPSCALER_ENABLE_AUTO_EXPOSURE,
                max_render_size: dims(render),
                max_upscale_size: dims(output),
                fp_message: None,
                backend_interface: interface,
            },
        ))?;
        let desc = sdk(ffx_fsr3_upscaler_get_shared_resource_descriptions(&context))?;
        let mut shared = Vec::new();
        for d in [
            desc.dilated_depth,
            desc.dilated_motion_vectors,
            desc.reconstructed_prev_nearest_depth,
        ] {
            let texture = sdk(backend
                .borrow()
                .ffx_create_texture_wgpu(FfxEffect::Fsr3Upscaler, &d))?;
            shared.push((texture, d));
        }
        Ok(Self {
            backend,
            context,
            shared,
            render: dims(render),
            output: dims(output),
        })
    }

    pub(super) fn memory(&mut self) -> Result<(u64, u64)> {
        let internal = sdk(ffx_fsr3_upscaler_context_get_gpu_memory_usage(&mut self.context))?;
        let shared = self.shared.iter().map(|(tex, _)| u64::from(tex.width()) * u64::from(tex.height())
            * u64::from(tex.format().block_copy_size(None).unwrap())).sum();
        Ok((internal.total_usage_in_bytes, shared))
    }

    pub(super) fn observe(&mut self, enabled: bool) {
        self.backend.borrow_mut().set_job_observer(enabled.then(|| Box::new(|o: &mut sp_fidelity_wgpu::FfxWgpuJobObservation<'_>| {
            if !o.after {
                let reads = o.resources.iter().filter(|r| !r.writable).count();
                eprintln!("FSR_JOB {:?} {} inputs={reads}", o.job.job_type(), o.job.job_label);
            }
        }) as sp_fidelity_wgpu::FfxWgpuJobObserver));
    }

    pub fn record<T: std::borrow::Borrow<wgpu::Texture>>(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        f: Frame<T>,
    ) -> Result<()> {
        let read = FFX_RESOURCE_STATE_COMPUTE_READ;
        let write = FFX_RESOURCE_STATE_UNORDERED_ACCESS;
        let mut backend = self.backend.borrow_mut();
        let list = backend.ffx_get_command_list_wgpu(std::mem::replace(
            encoder,
            device.create_command_encoder(&Default::default()),
        ));
        let mut shared = |i: usize| {
            let (tex, d) = &self.shared[i];
            backend.ffx_get_described_resource_wgpu(tex, d.resource_description, d.name, write)
        };
        let desc = FfxFsr3UpscalerDispatchDescription {
            command_list: list,
            dilated_depth: shared(0),
            dilated_motion_vectors: shared(1),
            reconstructed_prev_nearest_depth: shared(2),
            color: backend.ffx_get_resource_wgpu(f.colour.borrow(), "scene colour", read),
            depth: backend.ffx_get_resource_wgpu(f.depth.borrow(), "device depth", read),
            motion_vectors: backend.ffx_get_resource_wgpu(f.motion.borrow(), "camera motion", read),
            reactive: backend.ffx_get_resource_wgpu(f.reactive.borrow(), "reactivity", read),
            output: backend.ffx_get_resource_wgpu(f.output.borrow(), "upscaled colour", write),
            jitter_offset: FfxFloatCoords2D {
                x: f.jitter[0],
                y: f.jitter[1],
            },
            motion_vector_scale: FfxFloatCoords2D {
                x: self.render.width as f32,
                y: self.render.height as f32,
            },
            render_size: self.render,
            upscale_size: self.output,
            enable_sharpening: f.sharpness.is_some(),
            sharpness: f.sharpness.unwrap_or_default(),
            frame_time_delta: f.delta_ms,
            pre_exposure: 1.,
            reset: f.reset,
            camera_near: f.near,
            camera_far: f.far,
            camera_fov_angle_vertical: f.fov_y,
            view_space_to_meters_factor: f.meters_per_unit,
            ..Default::default()
        };
        drop(backend);
        let status = ffx_fsr3_upscaler_context_dispatch(&mut self.context, &desc);
        let mut backend = self.backend.borrow_mut();
        *encoder = backend
            .ffx_take_command_list_wgpu(list)
            .ok_or_else(|| anyhow!("FSR lost its command list"))?;
        if let Some(e) = backend.take_job_error() {
            return Err(e.into());
        }
        sdk(status)
    }
}

impl Drop for Upscaler {
    fn drop(&mut self) {
        let _ = ffx_fsr3_upscaler_context_destroy(&mut self.context);
    }
}
