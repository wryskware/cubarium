//! FAR-512 (2026-10-20): a pass's work counters, a debug switch. A small storage buffer, its
//! first word the switch and the rest `SLOTS` counters the shaders add to (`atomicAdd`) only
//! while the switch is on; off, a pass pays one uniform branch. Read back after a frame with
//! [`WorkCounter::read`] (it waits on the GPU: tools and captures only, never the app's frame).
#![forbid(unsafe_code)]

use anyhow::Result;

use super::Gpu;

pub(crate) struct WorkCounter {
    buffer: wgpu::Buffer,
    read: wgpu::Buffer,
    on: bool,
}

impl WorkCounter {
    /// The counters after the four-word header (a shader's struct may declare fewer: the
    /// mesh's and the plants' 28, the water's 48).
    pub const SLOTS: usize = 72;
    pub(super) const BYTES: u64 = 16 + 4 * Self::SLOTS as u64;

    pub fn new(gpu: &Gpu, label: &str) -> Self {
        Self::with_tail(gpu, label, 0)
    }

    /// A raster feedback buffer can share the binding after the counters.
    /// Resets and readbacks cover only the counter prefix.
    pub fn with_tail(gpu: &Gpu, label: &str, tail: u64) -> Self {
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: Self::BYTES + tail,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: Self::BYTES,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buffer, 0, &[0u8; Self::BYTES as usize]);
        Self { buffer, read, on: false }
    }

    pub fn copy_and_clear_tail(&self, encoder: &mut wgpu::CommandEncoder, to: &wgpu::Buffer) {
        encoder.copy_buffer_to_buffer(&self.buffer, Self::BYTES, to, 0, to.size());
        encoder.clear_buffer(&self.buffer, Self::BYTES, Some(to.size()));
    }

    pub fn binding(&self) -> wgpu::BindingResource<'_> {
        self.buffer.as_entire_binding()
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// Turn counting on or off (from the next frame).
    pub fn set(&mut self, gpu: &Gpu, on: bool) {
        if on != self.on {
            self.on = on;
            gpu.queue.write_buffer(&self.buffer, 0, &u32::from(on).to_le_bytes());
        }
    }

    /// Before a frame's passes: the counters back to zero while counting.
    pub fn begin(&self, gpu: &Gpu) {
        if self.on {
            let mut bytes = [0u8; Self::BYTES as usize];
            bytes[0] = 1;
            gpu.queue.write_buffer(&self.buffer, 0, &bytes);
        }
    }

    /// Capture an indirect draw's GPU-owned instance count alongside this frame's counters.
    pub fn indirect_instances(&self, encoder: &mut wgpu::CommandEncoder, slot: usize, args: &wgpu::Buffer, draw: usize) {
        debug_assert!(self.on && slot < Self::SLOTS);
        encoder.copy_buffer_to_buffer(args, (16 * draw + 4) as u64, &self.buffer, (16 + 4 * slot) as u64, 4);
    }

    /// PLANT-WHY: word `word` of an indirect draw's GPU-owned arguments into `slot` (the last
    /// copy into a slot wins).
    pub fn indirect_word(&self, encoder: &mut wgpu::CommandEncoder, slot: usize, args: &wgpu::Buffer, draw: usize, word: usize) {
        debug_assert!(self.on && slot < Self::SLOTS && word < 4);
        encoder.copy_buffer_to_buffer(args, (16 * draw + 4 * word) as u64, &self.buffer, (16 + 4 * slot) as u64, 4);
    }

    /// After the frame's passes, into `encoder`: the counters copied out while counting.
    pub fn finish(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.on {
            encoder.copy_buffer_to_buffer(&self.buffer, 0, &self.read, 0, Self::BYTES);
        }
    }

    /// The counters the last finished frame copied out (waits on the GPU).
    pub fn read(&self, gpu: &Gpu) -> Result<[u32; Self::SLOTS]> {
        let slice = self.read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(None, std::time::Duration::from_secs(10))?;
        let mut out = [0u32; Self::SLOTS];
        {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("work counters: {e:?}"))?;
            for (i, v) in out.iter_mut().enumerate() {
                let at = 16 + 4 * i;
                *v = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            }
        }
        self.read.unmap();
        Ok(out)
    }
}

/// The layout entry for a counter buffer at `binding`, seen by `visibility`.
pub(crate) fn layout_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}
