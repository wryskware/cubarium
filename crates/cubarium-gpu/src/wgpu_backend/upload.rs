//! Mapped frame uploads. Every copy belongs to its encoder, including rollback.
#![forbid(unsafe_code)]

use super::{Gpu, MapReply};
use anyhow::{Context, Result, ensure};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

pub fn texture_bytes(size: wgpu::Extent3d, texel: u32) -> u64 {
    u64::from((size.width * texel).div_ceil(256) * 256)
        * u64::from(size.height)
        * u64::from(size.depth_or_array_layers)
}

pub fn buffer(gpu: &Gpu, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(4).div_ceil(4) * 4,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The device's whole buffer limit unless a diagnostic run asks for smaller segments.
static SEGMENT_CAP: AtomicU64 = AtomicU64::new(0);
/// Room each segment keeps past its share for a split's tail (one texture row at most,
/// plus 256-byte alignment). A 2048-wide row of 16-byte texels is 32 KiB.
const SEGMENT_SLACK: u64 = 64 * 1024;

/// Diagnostics only: cap each upload segment at `bytes` (0 restores the device's
/// `max_buffer_size`). Rings built after the call split at the smaller size, so a
/// small world can exercise the split path for a parity check.
#[doc(hidden)]
pub fn set_segment_cap(bytes: u64) {
    SEGMENT_CAP.store(bytes, Ordering::Relaxed);
}

fn segment_cap(gpu: &Gpu) -> u64 {
    let max = gpu.device.limits().max_buffer_size;
    let cap = match SEGMENT_CAP.load(Ordering::Relaxed) {
        0 => max,
        c => c.min(max),
    };
    cap / 256 * 256
}

/// Segment sizes for one slot of `total` bytes: one buffer when it fits the cap (as
/// before UPLOAD-SPLIT), else full segments with `SEGMENT_SLACK` of headroom each.
fn segment_sizes(total: u64, cap: u64) -> Vec<u64> {
    if total <= cap || cap <= SEGMENT_SLACK * 2 {
        return vec![total];
    }
    let usable = cap - SEGMENT_SLACK;
    let mut left = total;
    let mut sizes = vec![];
    while left > 0 {
        let take = left.min(usable);
        sizes.push(((take + SEGMENT_SLACK).div_ceil(256) * 256).min(cap));
        left -= take;
    }
    sizes
}

struct Segment {
    buffer: wgpu::Buffer,
    ready: MapReply,
}
fn is_ready(s: &Segment) -> bool {
    s.ready.lock().unwrap_or_else(|e| e.into_inner()).is_some()
}
struct Slot {
    /// Each at most the device's `max_buffer_size`, so a 512x128x512 world's ring
    /// fits the default device's 256 MB.
    segments: Vec<Segment>,
}
pub struct UploadRing {
    slots: Vec<Slot>,
    flight: VecDeque<usize>,
}

impl UploadRing {
    pub fn new(gpu: &Gpu, size: u64, count: usize) -> Self {
        let total = size.max(256).div_ceil(256) * 256;
        let sizes = segment_sizes(total, segment_cap(gpu));
        Self {
            slots: (0..count)
                .map(|_| Slot {
                    segments: sizes
                        .iter()
                        .map(|&size| Segment {
                            buffer: gpu.buffer(&wgpu::BufferDescriptor {
                                label: Some("frame upload ring"),
                                size,
                                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                                mapped_at_creation: true,
                            }),
                            ready: Arc::new(Mutex::new(Some(Ok(())))),
                        })
                        .collect(),
                })
                .collect(),
            flight: VecDeque::with_capacity(count),
        }
    }
    /// How many buffers each slot holds.
    pub fn segments(&self) -> usize {
        self.slots.first().map_or(0, |s| s.segments.len())
    }
    pub fn begin(&mut self, gpu: &Gpu, slot: usize) -> Result<Upload<'_>> {
        gpu.device.poll(wgpu::PollType::Poll)?;
        ensure!(
            !self.flight.contains(&slot),
            "upload slot is still in flight"
        );
        let s = &self.slots[slot];
        for seg in &s.segments {
            let mut ready = seg.ready.lock().unwrap_or_else(|e| e.into_inner());
            match ready.as_ref() {
                None => anyhow::bail!("upload slot mapping is pending"),
                Some(Err(_)) => {
                    let result = ready.take().context("upload slot mapping is pending")?;
                    result.context("map upload slot")?;
                }
                Some(Ok(())) => {}
            }
        }
        let mut upload = Upload {
            segments: &s.segments,
            views: s.segments.iter().map(|_| None).collect(),
            seg: 0,
            cursor: 0,
        };
        // The first segment is always this frame's, as the single buffer was.
        upload.acquire(0)?;
        self.flight.push_back(slot);
        Ok(upload)
    }
    pub fn reclaim_completed(&mut self) {
        while self
            .flight
            .front()
            .is_some_and(|&i| self.slots[i].segments.iter().all(is_ready))
        {
            self.flight.pop_front();
        }
    }
    pub fn available(&self) -> Option<usize> {
        (0..self.slots.len())
            .find(|i| !self.flight.contains(i) && self.slots[*i].segments.iter().all(is_ready))
    }
    pub fn discard_last(&mut self) {
        if let Some(&slot) = self.flight.back() {
            self.discard_slot(slot);
        }
    }
    pub fn retire(&mut self) {
        self.flight.pop_front();
    }
    pub fn discard_slot(&mut self, slot: usize) {
        if self.flight.back() != Some(&slot) {
            return;
        }
        if let Some(i) = self.flight.pop_back() {
            for s in &self.slots[i].segments {
                // No submitted command reads this buffer. A dropped encoder never
                // runs its map-on-submit callback, so request the mapping ourselves.
                if !is_ready(s) {
                    let ready = s.ready.clone();
                    s.buffer
                        .slice(..)
                        .map_async(wgpu::MapMode::Write, move |r| {
                            *ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                        });
                }
            }
        }
    }
}

pub struct Upload<'a> {
    segments: &'a [Segment],
    /// A segment's view once this frame writes to it; untouched later segments stay
    /// mapped and ready for the next frame.
    views: Vec<Option<wgpu::BufferViewMut>>,
    seg: usize,
    cursor: u64,
}
impl Upload<'_> {
    fn acquire(&mut self, seg: usize) -> Result<()> {
        if self.views[seg].is_some() {
            return Ok(());
        }
        let s = &self.segments[seg];
        let mut ready = s.ready.lock().unwrap_or_else(|e| e.into_inner());
        ready
            .take()
            .context("upload slot mapping is pending")?
            .context("map upload slot")?;
        self.views[seg] = Some(s.buffer.slice(..).get_mapped_range_mut()?);
        Ok(())
    }
    /// Bytes free in the current segment after aligning to `alignment`.
    fn room(&self, alignment: u64) -> u64 {
        let at = self.cursor.div_ceil(alignment) * alignment;
        self.segments[self.seg].buffer.size().saturating_sub(at)
    }
    fn advance(&mut self) -> Result<()> {
        ensure!(
            self.seg + 1 < self.segments.len(),
            "frame upload ring capacity exceeded"
        );
        self.seg += 1;
        self.cursor = 0;
        self.acquire(self.seg)
    }
    /// Reserves `bytes` in the current segment; the caller checked `room`.
    fn reserve(&mut self, bytes: u64, alignment: u64) -> Result<(usize, u64)> {
        let offset = self.cursor.div_ceil(alignment) * alignment;
        self.cursor = offset.checked_add(bytes).context("upload size overflow")?;
        ensure!(
            self.cursor <= self.segments[self.seg].buffer.size(),
            "frame upload ring capacity exceeded"
        );
        Ok((self.seg, offset))
    }
    pub fn bytes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Buffer,
        offset: u64,
        bytes: &[u8],
    ) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        ensure!(
            bytes.len() % 4 == 0 && offset % 4 == 0,
            "buffer upload must be word aligned"
        );
        ensure!(
            offset
                .checked_add(bytes.len() as u64)
                .is_some_and(|end| end <= target.size()),
            "buffer upload exceeds destination"
        );
        // Whole when it fits the segment; otherwise in word-aligned pieces.
        let mut done = 0usize;
        while done < bytes.len() {
            let room = self.room(4) / 4 * 4;
            if room == 0 {
                self.advance()?;
                continue;
            }
            let n = (room as usize).min(bytes.len() - done);
            let (seg, at) = self.reserve(n as u64, 4)?;
            self.views[seg]
                .as_mut()
                .unwrap()
                .slice(at as usize..at as usize + n)
                .copy_from_slice(&bytes[done..done + n]);
            encoder.copy_buffer_to_buffer(
                &self.segments[seg].buffer,
                at,
                target,
                offset + done as u64,
                n as u64,
            );
            done += n;
        }
        Ok(())
    }
    pub fn texture(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        origin: wgpu::Origin3d,
        size: wgpu::Extent3d,
        texel: u32,
        bytes: &[u8],
    ) -> Result<()> {
        self.texture_rows(
            encoder,
            target,
            origin,
            size,
            texel,
            bytes,
            size.width * texel,
            size.height,
        )
    }
    /// Source rows can be the full plane or fixed 8³ packed brick rows. Neither
    /// a temporary brick vector nor padding initialization is necessary.
    pub fn texture_rows(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        origin: wgpu::Origin3d,
        size: wgpu::Extent3d,
        texel: u32,
        bytes: &[u8],
        source_stride: u32,
        source_height: u32,
    ) -> Result<()> {
        let row = size.width * texel;
        let stride = row.div_ceil(256) * 256;
        let (h, depth) = (size.height, size.depth_or_array_layers);
        if texture_bytes(size, texel) == 0 {
            return Ok(());
        }
        let layer = u64::from(stride) * u64::from(h);
        // Whole layers while they fit the segment (all of them in one copy when the
        // ring is one buffer, as before); a layer that straddles a segment's end goes
        // in rows.
        let (mut z, mut y) = (0u32, 0u32);
        while z < depth {
            let room = self.room(256);
            let (rows, layers) = if y == 0 && room >= layer {
                (h, ((room / layer) as u32).min(depth - z))
            } else {
                (((room / u64::from(stride)) as u32).min(h - y), 1)
            };
            if rows == 0 {
                self.advance()?;
                continue;
            }
            let piece = wgpu::Extent3d {
                width: size.width,
                height: rows,
                depth_or_array_layers: layers,
            };
            let (seg, at) = self.reserve(texture_bytes(piece, texel), 256)?;
            let view = self.views[seg].as_mut().unwrap();
            for dz in 0..layers {
                for dy in 0..rows {
                    let src = (((z + dz) * source_height + y + dy) * source_stride) as usize;
                    let dst = at as usize + ((dz * rows + dy) * stride) as usize;
                    view.slice(dst..dst + row as usize)
                        .copy_from_slice(&bytes[src..src + row as usize]);
                }
            }
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &self.segments[seg].buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: at,
                        bytes_per_row: Some(stride),
                        rows_per_image: Some(rows),
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: origin.x,
                        y: origin.y + y,
                        z: origin.z + z,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                piece,
            );
            if layers > 1 || y + rows == h {
                z += layers;
                y = 0;
            } else {
                y += rows;
            }
        }
        Ok(())
    }
    pub fn finish(mut self, encoder: &mut wgpu::CommandEncoder) {
        for (seg, view) in self.segments.iter().zip(self.views.iter_mut()) {
            if view.take().is_some() {
                seg.buffer.unmap();
                let ready = seg.ready.clone();
                encoder.map_buffer_on_submit(&seg.buffer, wgpu::MapMode::Write, .., move |r| {
                    *ready.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                });
            }
        }
    }
}
impl Drop for Upload<'_> {
    fn drop(&mut self) {
        for (seg, view) in self.segments.iter().zip(self.views.iter_mut()) {
            if view.take().is_some() {
                seg.buffer.unmap();
            }
        }
    }
}

impl UploadRing {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    pub fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.slots"), &self.slots);
        crate::memory::deque(visit, &format!("{path}.flight"), &self.flight);
        for slot in &self.slots {
            crate::memory::vec(visit, &format!("{path}.slots.segments"), &slot.segments);
        }
    }
}

impl UploadRing {
    /// Explicit mapped wgpu buffer size: device/driver storage, not Rust heap.
    /// Kept separate because unified-memory drivers may charge some or all to RSS.
    pub fn mapped_upload_bytes(&self) -> u64 {
        self.slots
            .iter()
            .flat_map(|s| &s.segments)
            .map(|s| s.buffer.size())
            .sum()
    }
}
