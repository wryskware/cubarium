//! SKY-CUT (RENDER-ARCH §1.2, 2026-10-20): the slicer's sky fan, out of the frame.
//!
//! Under a slicer cut, `rcSky` adds back the share of the staged sky plane's 17-ray fan that
//! only terrain above the cut blocked (`rcSkyCut`, RC-FIX). That share depends on the open
//! cell, the cut's level and the terrain alone, so it is cast once per cell into an f32 a
//! cell (`shaders/rcore_skycut.wgsl`) and read there: the same f32 the per-pixel
//! fan gives, so the same picture. It is rebuilt when the level, the brick skipping
//! or the terrain changes ([`SkyCut::invalidate`], called from the core's brick patch); with
//! no cut nothing reads it and nothing is built.
//!
//! It holds every cell under the cut, whatever its sky plane: the plane is read at draw time,
//! so a new plane needs no rebuild. An f32 rather than a byte keeps it exact (4 bytes a cell:
//! 31.5 MB on the wide world, 134 MB, the portable binding limit, at 512x128x512). It is a
//! storage buffer, not an image: the core's passes already use the device's 21 sampled
//! images a stage.
//!
//! [`SkyCut`] is a cheap clone of shared handles, so a second primary drawing the same
//! world (the mesh path) reads and keeps current the same cells.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use anyhow::ensure;

use super::super::Gpu;

pub(super) const SKYCUT: &str = include_str!("../../../shaders/rcore_skycut.wgsl");

/// The binding `rcore.wgsl` reads the cells at, in every pass's group 1.
pub const BINDING: u32 = 9;

/// The rebuild kernel and its group-1 layout (bricks, the cells, the parameters).
#[derive(Clone)]
pub struct SkyCutPipelines {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl SkyCutPipelines {
    pub(super) fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, core_source: &str, constants: &[(&str, f64)]) -> anyhow::Result<Self> {
        let source = format!("{core_source}\n{}", super::strip_imports(SKYCUT));
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core sky cut"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::layout(gpu, "core sky cut", &[
            super::entry(1, super::uint3d(), cs),
            super::entry(2, super::uint3d(), cs),
            super::entry(24, super::storage_buffer(false), cs),
            super::entry(25, super::uniform(false), cs),
        ]);
        let pipeline = super::compute(gpu, "core sky cut", &module, "skyCutBuild", &[Some(world_layout), Some(&layout)], constants);
        Ok(Self { pipeline, layout })
    }
}

/// The group-1 layout entry for the cells, in `stages`.
pub fn layout_entry(stages: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    super::entry(BINDING, super::storage_buffer(true), stages)
}

/// What the cells were last built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    top: u32,
    skip: bool,
    per_pixel: bool,
}

struct State {
    built: Option<Key>,
    per_pixel: bool,
    timing: super::super::timing::Timing,
    pending: bool,
    last_ms: Option<f64>,
    rebuilds: u64,
}

/// The slicer's sky fan per cell, shared by every primary drawing one world.
#[derive(Clone)]
pub struct SkyCut {
    cells: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    params: wgpu::Buffer,
    world: (u32, u32, u32),
    state: Arc<Mutex<State>>,
}

const PARAM_BYTES: u64 = 48;

impl SkyCut {
    pub(super) fn new(gpu: &Gpu, pipes: &SkyCutPipelines, world: (u32, u32, u32), bricks: (&wgpu::TextureView, &wgpu::TextureView)) -> anyhow::Result<Self> {
        let bytes = 4 * u64::from(world.0) * u64::from(world.1) * u64::from(world.2);
        ensure!(
            bytes <= u64::from(gpu.device.limits().max_storage_buffer_binding_size),
            "the slicer's sky fan per cell takes {bytes} bytes, over the device's storage binding limit"
        );
        let cells = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut cells"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let params = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky cut"),
            size: PARAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = super::group(gpu, "core sky cut", &pipes.layout, &[
            (1, wgpu::BindingResource::TextureView(bricks.0)),
            (2, wgpu::BindingResource::TextureView(bricks.1)),
            (24, cells.as_entire_binding()),
            (25, params.as_entire_binding()),
        ]);
        Ok(Self {
            cells,
            pipeline: pipes.pipeline.clone(),
            group,
            params,
            world,
            state: Arc::new(Mutex::new(State {
                built: None,
                per_pixel: false,
                timing: Default::default(),
                pending: false,
                last_ms: None,
                rebuilds: 0,
            })),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The cells, for binding [`BINDING`] of a pass's group 1.
    pub fn binding(&self) -> wgpu::BindingResource<'_> {
        self.cells.as_entire_binding()
    }

    /// The terrain changed: rebuild before the next cut frame.
    pub fn invalidate(&self) {
        self.state().built = None;
    }

    /// Cast the fan per shaded texel instead (the reference the cells are checked against).
    pub fn set_per_pixel(&self, on: bool) {
        self.state().per_pixel = on;
    }

    pub fn per_pixel(&self) -> bool {
        self.state().per_pixel
    }

    /// How many times the cells were rebuilt.
    pub fn rebuilds(&self) -> u64 {
        self.state().rebuilds
    }

    /// The last rebuild's GPU time, ms, once a wait has seen it through.
    pub fn last_rebuild_ms(&self, gpu: &Gpu) -> Option<f64> {
        let mut s = self.state();
        Self::retire(&mut s, gpu);
        s.last_ms
    }

    fn retire(s: &mut State, gpu: &Gpu) {
        if !s.pending {
            return;
        }
        s.timing.retire();
        if let Some(t) = s.timing.stamps() {
            s.pending = false;
            s.last_ms = Some(t[1].wrapping_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6);
        }
    }

    /// Record a rebuild into `encoder` ahead of the frame's passes when the cells are not the
    /// ones for a cut at `top` (`CoreView::visible_top`) with brick skipping `skip`; whether
    /// it rebuilt. Uncut (`top` at the world's height) nothing reads it: nothing to do.
    pub fn ensure(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, world: &wgpu::BindGroup, top: u32, skip: bool) -> bool {
        let (w, h, d) = self.world;
        let top = top.clamp(1, h);
        if top >= h {
            return false;
        }
        let mut s = self.state();
        let key = Key { top, skip, per_pixel: s.per_pixel };
        if s.built == Some(key) {
            return false;
        }
        if s.pending {
            // The last rebuild's stamps, if its frame is done; a frame still in flight drops them.
            Self::retire(&mut s, gpu);
            s.pending = false;
        }
        let words = [top, skip as u32, key.per_pixel as u32, 0, 0, 0, 0, 0, w, top, d, 0];
        let bytes: Vec<u8> = words.iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.params, 0, &bytes);
        let frame = s.timing.begin(gpu, 2);
        if let Some(f) = &frame {
            f.stamp(encoder, 0);
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core sky cut"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.group, &[]);
            pass.dispatch_workgroups(w.div_ceil(4), top.div_ceil(4), d.div_ceil(4));
        }
        match frame {
            Some(f) => {
                f.stamp(encoder, 1);
                s.timing.finish(encoder, f);
                s.pending = true;
            }
            None => s.timing.retire(),
        }
        s.built = Some(key);
        s.rebuilds += 1;
        true
    }
}
