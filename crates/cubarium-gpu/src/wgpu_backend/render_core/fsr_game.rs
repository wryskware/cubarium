//! FSR-PORT (from the fsr-spike trial): the frame inputs FSR reads, made from the core's
//! jittered frame (device depth, camera motion by depth, a reactive mask), FSR's dispatch, and
//! the sky share put back in alpha for the atmosphere.
//!
//! The SDK owns an Rc context. Keep it on one thread so the hosted renderer
//! remains movable, and return its command encoder before recording overlays.
//! This handoff neither submits commands nor waits on the GPU.
use super::{CS, Gpu, Image, compute, entry, float2d, group, image, layout, sampled, storage, storage_buffer, uniform};
use super::fsr::{Frame, Upscaler};
use super::temporal::FsrSettings;
use anyhow::{Context, Result, ensure};
use std::sync::mpsc::{self, Sender};

/// The FSR inputs' WGSL: SENSOR's read of the sensor view's marks (`rcore_sensor_mark.wgsl`),
/// then `fsr_game.wgsl`.
fn source() -> String {
    format!("{}\n{}", super::sensor::MARK, include_str!("fsr_game.wgsl"))
}

type Encoder = wgpu::CommandEncoder;
/// `fsr_game.wgsl`'s `Params`: the temporal resolve's 16 rows, then the two bends (PLANT-MV).
const PARAMS_ROWS: usize = 18;
struct Record {
    encoder: Encoder,
    frame: Frame<wgpu::Texture>,
    counting: bool,
    reply: Sender<(Encoder, Result<()>)>,
}

struct Owner {
    tx: Option<Sender<Record>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Owner {
    fn new(device: wgpu::Device, scene: (u32, u32), size: (u32, u32)) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Record>();
        let (ready, created) = mpsc::channel();
        let thread = std::thread::Builder::new().name("FSR recording".into()).spawn(move || {
            let mut fsr = match Upscaler::new(&device, scene, size) {
                Ok(fsr) => fsr,
                Err(e) => { let _ = ready.send(Err(e)); return; }
            };
            if ready.send(Ok(())).is_err() { return; }
            for Record { mut encoder, frame, counting, reply } in rx {
                fsr.observe(counting);
                if counting && let Ok((internal, shared)) = fsr.memory() {
                    eprintln!("FSR_BYTES internal={internal} shared={shared}");
                }
                let status = fsr.record(&device, &mut encoder, frame);
                let _ = reply.send((encoder, status));
            }
        })?;
        let owner = Self { tx: Some(tx), thread: Some(thread) };
        created.recv().context("FSR initialization thread stopped")??;
        Ok(owner)
    }

    fn record(&self, device: &wgpu::Device, encoder: &mut Encoder, frame: Frame<wgpu::Texture>, counting: bool) -> Result<()> {
        let (reply, result) = mpsc::channel();
        let current = std::mem::replace(encoder, device.create_command_encoder(&Default::default()));
        self.tx.as_ref().unwrap().send(Record { encoder: current, frame, counting, reply })
            .map_err(|_| anyhow::anyhow!("FSR recording thread stopped"))?;
        let (recorded, status) = result.recv().context("FSR recording thread failed")?;
        *encoder = recorded;
        status
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

/// PLANT-MV: the velocity target's "nobody wrote" word (two f16 NaNs; `pack2x16float` of a
/// finite vector never makes it).
pub(super) const NO_VELOCITY: u32 = u32::MAX;

/// PLANT-MV: with object motion on, the velocity target (scene size; previous minus current
/// UV, y down, no jitter, as two f16 in one R32Uint word: Rg16Float's bits, in a format every
/// device can write from the plant shade) and the inputs pass that reads it.
struct Objects {
    velocity: Image,
    prepare: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

pub(super) struct GameResolve {
    pub scene: (u32, u32),
    pub settings: FsrSettings,
    owner: Owner,
    objects: Option<Objects>,
    depth: Image,
    motion: Image,
    reactive: Image,
    rgb: Image,
    pub result: Image,
    pub display: wgpu::BindGroup,
    /// FSR's copy of the temporal camera rows (`fsr_game.wgsl`'s `Params`).
    params: wgpu::Buffer,
    prepare: wgpu::ComputePipeline,
    prep_layout: wgpu::BindGroupLayout,
    coverage: wgpu::ComputePipeline,
    cover_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl GameResolve {
    pub fn new(gpu: &Gpu, scene: (u32,u32), size: (u32,u32), display: &wgpu::BindGroupLayout, settings: FsrSettings) -> Result<Self> {
        use wgpu::{TextureFormat as F, TextureViewDimension::D2};
        ensure!((0.0..=1.0).contains(&settings.sharpness), "FSR sharpness must be in 0..=1");
        ensure!((0.0..=1.0).contains(&settings.reactive), "FSR's reactive mask must be in 0..=1");
        ensure!(settings.meters_per_voxel.is_finite() && settings.meters_per_voxel > 0., "FSR requires positive metres per voxel");
        let owner = Owner::new(gpu.device.clone(), scene, size)?;
        let usage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        // PLANT-MV's tests read the inputs back.
        #[cfg(test)]
        let usage = usage | wgpu::TextureUsages::COPY_SRC;
        let make = |name, (w,h), fmt| image(gpu, name, (w,h,1), wgpu::TextureDimension::D2, fmt, usage);
        let result = make("FSR with sky coverage", size, F::Rgba16Float);
        let display = group(gpu, "FSR display", display, &[(0, wgpu::BindingResource::TextureView(&result.view))]);
        let prep_layout = layout(gpu, "FSR inputs", &[
            entry(0,sampled(wgpu::TextureSampleType::Uint,D2),CS), entry(1,storage(F::R32Float,D2),CS),
            entry(2,storage(F::Rg16Float,D2),CS), entry(3,storage(F::R32Float,D2),CS),
            entry(4,uniform(false),CS), entry(10,storage_buffer(true),CS),
        ]);
        let cover_layout = layout(gpu, "FSR coverage", &[
            entry(4,uniform(false),CS), entry(5,storage(F::Rgba16Float,D2),CS),
            entry(6,sampled(wgpu::TextureSampleType::Float {filterable:true},D2),CS), entry(7,float2d(),CS),
            entry(8,wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),CS),
        ]);
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("FSR frame inputs and coverage"), source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let prepare = compute(gpu, "FSR inputs", &shader, "prepare", &[Some(&prep_layout)], &[]);
        let coverage = compute(gpu, "FSR coverage", &shader, "coverage", &[Some(&cover_layout)], &[]);
        // PLANT-MV: with object motion, the rows FSR's inputs pass reads its bends from too.
        let objects = settings.object_motion.then(|| {
            let layout = layout(gpu, "FSR inputs with object motion", &[
                entry(0,sampled(wgpu::TextureSampleType::Uint,D2),CS), entry(1,storage(F::R32Float,D2),CS),
                entry(2,storage(F::Rg16Float,D2),CS), entry(3,storage(F::R32Float,D2),CS),
                entry(4,uniform(false),CS), entry(9,sampled(wgpu::TextureSampleType::Uint,D2),CS),
                entry(10,storage_buffer(true),CS),
            ]);
            Objects {
                velocity: image(gpu, "FSR plant velocity", (scene.0, scene.1, 1), wgpu::TextureDimension::D2, F::R32Uint,
                    usage | wgpu::TextureUsages::RENDER_ATTACHMENT),
                prepare: compute(gpu, "FSR inputs with object motion", &shader, "prepareObjects", &[Some(&layout)], &[]),
                layout,
            }
        });
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("FSR cameras"), size: PARAMS_ROWS as u64 * 16, mapped_at_creation: false,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        Ok(Self { scene, settings, owner, objects, depth: make("FSR device depth", scene, F::R32Float),
            motion: make("FSR motion", scene, F::Rg16Float), reactive: make("FSR reactive", scene, F::R32Float),
            rgb: make("FSR RGB", size, F::Rgba16Float), result, display, params, prepare, coverage, prep_layout, cover_layout, sampler })
    }

    /// PLANT-MV's tests: the velocity target (with object motion) and the motion FSR took.
    #[cfg(test)]
    pub fn motion_targets(&self) -> (Option<&wgpu::Texture>, &wgpu::Texture) {
        (self.objects.as_ref().map(|o| &o.velocity.texture), &self.motion.texture)
    }

    /// FSR-ON's tests: the reactive mask FSR took.
    #[cfg(test)]
    pub fn reactive_target(&self) -> &wgpu::Texture {
        &self.reactive.texture
    }

    /// PLANT-MV: the velocity target, with object motion on.
    pub fn velocity(&self) -> Option<&wgpu::TextureView> {
        self.objects.as_ref().map(|o| &o.velocity.view)
    }

    /// PLANT-MV: clear the velocity target to [`NO_VELOCITY`], before anything writes it.
    pub fn clear_velocity(&self, enc: &mut Encoder) {
        let Some(o) = &self.objects else { return };
        let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("FSR plant velocity clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &o.velocity.view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: f64::from(NO_VELOCITY), g: 0., b: 0., a: 0. }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }

    /// `rows`: the temporal resolve's camera rows for this frame (`temporal.wgsl`'s `Params`);
    /// `lens`: the far distance and the vertical field of view; `bends`: this frame's bend and
    /// the previous one's (read with object motion only).
    #[allow(clippy::too_many_arguments)]
    /// SENSOR: `sensor` the sensor view's record (or the resolve's placeholder), whose marked
    /// pixels take the reactive mask.
    #[allow(clippy::too_many_arguments)]
    pub fn record(&mut self, gpu: &Gpu, enc: &mut Encoder, src: &Image, surface: &Image, sensor: &wgpu::Buffer,
        rows: &[[f32;4];16], lens: [f32; 2], bends: [[f32; 4]; 2], counting: bool) -> Result<()> {
        // The game's resolve keeps other facts in these slots; FSR's shader reads the near
        // plane, the output size and the far distance there (as the trial's rows had them).
        let mut all = [[0f32; 4]; PARAMS_ROWS];
        all[..16].copy_from_slice(rows);
        all[16] = bends[0];
        all[17] = bends[1];
        let rows = &mut all;
        rows[7][3] = super::camera::NEAR;
        rows[8][3] = self.result.texture.width() as f32;
        rows[9][3] = self.result.texture.height() as f32;
        rows[15][2] = lens[0];
        rows[15][3] = lens[1];
        // FSR-ON: the reactive mask's value (`[light] fsr_reactive`) where something may move
        // with no motion vector; `Params::blend.x` carries it (the game's own resolve's row,
        // unused by FSR's passes).
        rows[13][0] = self.settings.reactive;
        gpu.queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&rows[..]));
        let params = &self.params;
        let tv = wgpu::BindingResource::TextureView;
        let common = [(0,tv(&surface.view)), (1,tv(&self.depth.view)),
            (2,tv(&self.motion.view)), (3,tv(&self.reactive.view)), (4,params.as_entire_binding()),
            (10,sensor.as_entire_binding())];
        let (inputs, prepare) = match &self.objects {
            None => (group(gpu, "FSR inputs", &self.prep_layout, &common), &self.prepare),
            Some(o) => {
                let mut entries = common.to_vec();
                entries.push((9, tv(&o.velocity.view)));
                (group(gpu, "FSR inputs with object motion", &o.layout, &entries), &o.prepare)
            }
        };
        let dispatch = |enc: &mut Encoder, name, pipe: &wgpu::ComputePipeline, group: &wgpu::BindGroup, (w,h): (u32,u32)| {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {label:Some(name), timestamp_writes:None});
            pass.set_pipeline(pipe);
            pass.set_bind_group(0,group,&[]);
            pass.dispatch_workgroups(w.div_ceil(8),h.div_ceil(8),1);
        };
        dispatch(enc, "FSR inputs", prepare, &inputs, self.scene);
        // The SDK subtracts its jitter from the source centre. The core adds
        // its jitter to the integration ray. UV motion already excludes both jitters.
        let [jx, jy, far, fov] = rows[15];
        self.owner.record(&gpu.device, enc, Frame {colour:src.texture.clone(), depth:self.depth.texture.clone(),
            motion:self.motion.texture.clone(), reactive:self.reactive.texture.clone(), output:self.rgb.texture.clone(),
            jitter:[-jx,-jy], reset:rows[14][2] == 0., near:super::camera::NEAR, far, fov_y:fov,
            delta_ms:1000./60., meters_per_unit:self.settings.meters_per_voxel,
            sharpness:(self.settings.sharpness > 0.).then_some(self.settings.sharpness)}, counting)?;
        let cover = group(gpu, "FSR coverage", &self.cover_layout, &[(4,params.as_entire_binding()), (5,tv(&self.result.view)),
            (6,tv(&src.view)), (7,tv(&self.rgb.view)), (8,wgpu::BindingResource::Sampler(&self.sampler))]);
        dispatch(enc, "FSR coverage", &self.coverage, &cover, (self.result.texture.width(), self.result.texture.height()));
        Ok(())
    }
}
