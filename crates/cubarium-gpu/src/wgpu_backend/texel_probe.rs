//! ASTRA D4: one texel of a texture read back without waiting. The copy goes into the
//! caller's encoder (a frame's own submission, so the texel is that frame's); once the
//! encoder is submitted, [`TexelProbe::arm`] maps the slot, and [`TexelProbe::poll`] hands
//! finished texels back oldest first. Nothing here blocks on the GPU.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

use super::Gpu;

type Reply = Arc<Mutex<Option<std::result::Result<(), wgpu::BufferAsyncError>>>>;

struct Slot<M> {
    buffer: wgpu::Buffer,
    ready: Reply,
    /// What the caller handed in with the texel, and the texel's size in bytes.
    meta: Option<(M, u32)>,
}

/// A small ring of one-texel read-backs, each carrying the caller's `M`.
pub struct TexelProbe<M> {
    slots: Vec<Slot<M>>,
    /// Recorded into an encoder not yet submitted.
    recorded: Vec<usize>,
    /// Mapping, oldest first.
    armed: VecDeque<usize>,
}

impl<M> TexelProbe<M> {
    pub fn new(gpu: &Gpu, slots: usize) -> Self {
        let slots = (0..slots.max(1))
            .map(|_| Slot {
                buffer: gpu.buffer(&wgpu::BufferDescriptor {
                    label: Some("texel probe"),
                    size: 256,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                ready: Arc::new(Mutex::new(None)),
                meta: None,
            })
            .collect();
        Self { slots, recorded: Vec::new(), armed: VecDeque::new() }
    }

    /// Probes recorded or mapping, not yet handed back.
    pub fn in_flight(&self) -> usize {
        self.recorded.len() + self.armed.len()
    }

    /// Copy texel `at` of `texture` into a free slot through `encoder`, with `meta`. False
    /// (nothing recorded) when every slot is in flight or `at` is off the texture. Submit
    /// the encoder, then [`Self::arm`]; or [`Self::discard_recorded`] if it is dropped.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, at: (u32, u32), meta: M) -> bool {
        if at.0 >= texture.width() || at.1 >= texture.height() {
            return false;
        }
        let Some(bytes) = texture.format().block_copy_size(None) else { return false };
        let Some(i) = self.slots.iter().position(|s| s.meta.is_none()) else { return false };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: at.0, y: at.1, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.slots[i].buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        self.slots[i].meta = Some((meta, bytes));
        self.recorded.push(i);
        true
    }

    /// Map the slots recorded since the last call: their encoder has been submitted.
    pub fn arm(&mut self) {
        for i in self.recorded.drain(..) {
            let slot = &mut self.slots[i];
            let ready = Arc::new(Mutex::new(None));
            slot.ready = ready.clone();
            slot.buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                *ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            });
            self.armed.push_back(i);
        }
    }

    /// Forget the slots recorded since the last [`Self::arm`]: their encoder was dropped.
    pub fn discard_recorded(&mut self) {
        for i in self.recorded.drain(..) {
            self.slots[i].meta = None;
        }
    }

    /// Hand back the probes finished on the GPU, oldest first: each one's `M` and its
    /// texel's bytes. Never waits.
    pub fn poll(&mut self, gpu: &Gpu, mut done: impl FnMut(M, &[u8])) -> Result<usize> {
        gpu.device.poll(wgpu::PollType::Poll)?;
        let mut n = 0;
        while let Some(&i) = self.armed.front() {
            let slot = &mut self.slots[i];
            let Some(result) = slot.ready.lock().unwrap_or_else(|e| e.into_inner()).take() else { break };
            self.armed.pop_front();
            let (meta, bytes) = slot.meta.take().expect("an armed probe carries its meta");
            let read = result.context("map texel probe").and_then(|_| {
                let view = slot.buffer.slice(..).get_mapped_range().map_err(|e| anyhow::anyhow!("texel probe: {e:?}"))?;
                done(meta, &view[..bytes as usize]);
                Ok(())
            });
            slot.buffer.unmap();
            read?;
            n += 1;
        }
        Ok(n)
    }

    /// Drop every probe in flight, handing nothing back.
    pub fn clear(&mut self) {
        self.discard_recorded();
        for i in self.armed.drain(..) {
            let slot = &mut self.slots[i];
            slot.buffer.unmap();
            slot.ready = Arc::new(Mutex::new(None));
            slot.meta = None;
        }
    }
}
