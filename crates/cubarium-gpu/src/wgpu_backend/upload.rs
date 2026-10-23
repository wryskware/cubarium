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
    /// Each at most the device's `max_buffer_size`.
    segments: Vec<Segment>,
}

/// The smallest one-shot buffer a frame that outgrows its slot takes (UPLOAD-RING), so the
/// small writes after a big one share it rather than each taking a buffer of their own.
const SPILL_MIN: u64 = 4 << 20;

/// What frames that outgrew their slot took in one-shot buffers ([`UploadRing::spilled`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spilled {
    /// One-shot buffers made.
    pub buffers: u64,
    /// Their bytes.
    pub bytes: u64,
}

/// **The frame upload ring** (UPLOAD-RING): one mapped slot per frame in flight, sized for
/// what one frame usually uploads (a frame's dirty bricks and small planes), not for a whole
/// world.
///
/// A frame that writes past its slot's end (the first frame, a load, a resize, a whole-plane
/// terrain change, a sun bake) goes on in **one-shot buffers**: mapped at creation, written
/// like a segment, unmapped when the frame is handed to its encoder and dropped there — the
/// encoder keeps each alive until the GPU has run its copies. The whole upload is in that
/// one frame, in the order it was written, so nothing is split across frames and nothing
/// draws half filled. A displaced frame's one-shot buffers go with its encoder.
pub struct UploadRing {
    slots: Vec<Slot>,
    flight: VecDeque<usize>,
    spilled: Spilled,
    /// [`SPILL_MIN`]; the tests make it smaller to take several one-shot buffers in a frame.
    spill_min: u64,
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
            spilled: Spilled::default(),
            spill_min: SPILL_MIN,
        }
    }
    /// How many buffers each slot holds.
    pub fn segments(&self) -> usize {
        self.slots.first().map_or(0, |s| s.segments.len())
    }
    /// One slot's bytes.
    pub fn slot_bytes(&self) -> u64 {
        self.slots
            .first()
            .map_or(0, |s| s.segments.iter().map(|g| g.buffer.size()).sum())
    }
    /// The one-shot buffers frames have taken past their slots, all told.
    pub fn spilled(&self) -> Spilled {
        self.spilled
    }
    pub fn begin<'a>(&'a mut self, gpu: &'a Gpu, slot: usize) -> Result<Upload<'a>> {
        gpu.poll_now()?;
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
            gpu,
            cap: segment_cap(gpu),
            segments: &s.segments,
            views: s.segments.iter().map(|_| None).collect(),
            spills: Vec::new(),
            spilled: &mut self.spilled,
            spill_min: self.spill_min,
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

/// One frame's writes into its slot, and past it into one-shot buffers ([`UploadRing`]).
pub struct Upload<'a> {
    gpu: &'a Gpu,
    /// The largest buffer the device makes, 256-aligned: no one-shot buffer is larger.
    cap: u64,
    segments: &'a [Segment],
    /// A segment's view once this frame writes to it; untouched later segments stay
    /// mapped and ready for the next frame.
    views: Vec<Option<wgpu::BufferViewMut>>,
    /// The one-shot buffers this frame took past its slot, each with its view while mapped.
    spills: Vec<(wgpu::Buffer, Option<wgpu::BufferViewMut>)>,
    spilled: &'a mut Spilled,
    spill_min: u64,
    /// The buffer being written: a slot segment below `segments.len()`, else the one-shot
    /// buffer `seg - segments.len()`.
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
    fn buffer(&self, seg: usize) -> &wgpu::Buffer {
        match seg.checked_sub(self.segments.len()) {
            None => &self.segments[seg].buffer,
            Some(i) => &self.spills[i].0,
        }
    }
    fn view(&mut self, seg: usize) -> &mut wgpu::BufferViewMut {
        match seg.checked_sub(self.segments.len()) {
            None => self.views[seg].as_mut(),
            Some(i) => self.spills[i].1.as_mut(),
        }
        .expect("a written buffer is mapped")
    }
    /// Bytes free in the current buffer after aligning to `alignment`.
    fn room(&self, alignment: u64) -> u64 {
        let at = self.cursor.div_ceil(alignment) * alignment;
        self.buffer(self.seg).size().saturating_sub(at)
    }
    /// On to the slot's next segment, or past the slot into a one-shot buffer of at least
    /// `need` bytes (the rest of the write under way), [`SPILL_MIN`] at least and the
    /// device's buffer limit at most.
    fn advance(&mut self, need: u64) -> Result<()> {
        self.cursor = 0;
        if self.seg + 1 < self.segments.len() {
            self.seg += 1;
            return self.acquire(self.seg);
        }
        let size = (need.max(self.spill_min).div_ceil(256) * 256).min(self.cap);
        let buffer = self.gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("frame upload spill"),
            size,
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        let view = buffer.slice(..).get_mapped_range_mut()?;
        self.spills.push((buffer, Some(view)));
        self.seg = self.segments.len() + self.spills.len() - 1;
        self.spilled.buffers += 1;
        self.spilled.bytes += size;
        Ok(())
    }
    /// Reserves `bytes` in the current buffer; the caller checked `room`.
    fn reserve(&mut self, bytes: u64, alignment: u64) -> Result<(usize, u64)> {
        let offset = self.cursor.div_ceil(alignment) * alignment;
        self.cursor = offset.checked_add(bytes).context("upload size overflow")?;
        ensure!(
            self.cursor <= self.buffer(self.seg).size(),
            "frame upload ring capacity exceeded"
        );
        Ok((self.seg, offset))
    }
    /// The one-shot buffers this frame has taken so far.
    pub fn spills(&self) -> usize {
        self.spills.len()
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
        // Whole when it fits the buffer; otherwise in word-aligned pieces.
        let mut done = 0usize;
        while done < bytes.len() {
            let room = self.room(4) / 4 * 4;
            if room == 0 {
                self.advance((bytes.len() - done) as u64)?;
                continue;
            }
            let n = (room as usize).min(bytes.len() - done);
            let (seg, at) = self.reserve(n as u64, 4)?;
            self.view(seg)
                .slice(at as usize..at as usize + n)
                .copy_from_slice(&bytes[done..done + n]);
            encoder.copy_buffer_to_buffer(
                self.buffer(seg),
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
        // Whole layers while they fit the buffer (all of them in one copy when it holds
        // them); a layer that straddles a buffer's end goes in rows.
        let (mut z, mut y) = (0u32, 0u32);
        while z < depth {
            let room = self.room(256);
            let (rows, layers) = if y == 0 && room >= layer {
                (h, ((room / layer) as u32).min(depth - z))
            } else {
                (((room / u64::from(stride)) as u32).min(h - y), 1)
            };
            if rows == 0 {
                // What is left of this texture: the rest of this layer, then whole layers.
                let left = u64::from(stride) * u64::from(h - y)
                    + layer * u64::from(depth - z - 1);
                self.advance(left)?;
                continue;
            }
            let piece = wgpu::Extent3d {
                width: size.width,
                height: rows,
                depth_or_array_layers: layers,
            };
            let (seg, at) = self.reserve(texture_bytes(piece, texel), 256)?;
            let view = self.view(seg);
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
                    buffer: self.buffer(seg),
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
    /// **Bricks, packed tight** (UPLOAD-RING): brick `k` of `boxes` is a cube of `edge`
    /// texels at most (`size` of it at `origin` in `target`), its source the `k`th
    /// `edge`³-texel slot of `src` (`x` fastest, rows of `edge` texels, `edge` rows a layer).
    ///
    /// A copy's rows are 256 bytes apart however short they are, so a brick alone in its
    /// rows would leave most of each one empty (an 8³ brick of 4-byte texels: 32 bytes of
    /// every 256). Bricks that fit side by side share rows instead: brick `j` of a group
    /// starts `j · edge · texel` bytes into the group's block (a copy's offset needs only the
    /// texel's alignment), so 8 such bricks fill one 16 KiB block.
    pub fn bricks(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        texel: u32,
        edge: u32,
        boxes: &[(wgpu::Origin3d, wgpu::Extent3d)],
        src: &[u8],
    ) -> Result<()> {
        let width = edge * texel;
        let (per_row, stride) = brick_rows(edge, texel);
        let block = brick_block(edge, texel);
        let slot = (edge * edge * edge * texel) as usize;
        ensure!(src.len() >= boxes.len() * slot, "brick upload source is short");
        for (g, group) in boxes.chunks(per_row as usize).enumerate() {
            if self.room(256) < block {
                let groups = boxes.len().div_ceil(per_row as usize) - g;
                self.advance(groups as u64 * block)?;
            }
            let (seg, at) = self.reserve(block, 256)?;
            let view = self.view(seg);
            for (j, (_, size)) in group.iter().enumerate() {
                let k = g * per_row as usize + j;
                let row = (size.width * texel) as usize;
                let base = at as usize + j * width as usize;
                for dz in 0..size.depth_or_array_layers {
                    for dy in 0..size.height {
                        let r = (dz * edge + dy) as usize;
                        let from = k * slot + r * width as usize;
                        let to = base + r * stride as usize;
                        view.slice(to..to + row).copy_from_slice(&src[from..from + row]);
                    }
                }
            }
            for (j, (origin, size)) in group.iter().enumerate() {
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: self.buffer(seg),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: at + u64::from(j as u32 * width),
                            bytes_per_row: Some(stride),
                            rows_per_image: Some(edge),
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: target,
                        mip_level: 0,
                        origin: *origin,
                        aspect: wgpu::TextureAspect::All,
                    },
                    *size,
                );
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
        // The one-shot buffers are the encoder's now: it keeps each until its copies ran.
        for (buffer, view) in self.spills.drain(..) {
            drop(view);
            buffer.unmap();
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
        for (buffer, view) in self.spills.drain(..) {
            drop(view);
            buffer.unmap();
        }
    }
}

/// How many `edge`-texel brick rows of `texel` bytes share one 256-byte copy row, and the
/// copy's row pitch ([`Upload::bricks`]).
pub fn brick_rows(edge: u32, texel: u32) -> (u32, u32) {
    let width = edge * texel;
    if width > 0 && width <= 256 && 256 % width == 0 {
        (256 / width, 256)
    } else {
        (1, width.div_ceil(256) * 256)
    }
}

/// The bytes one group of side-by-side bricks takes in an upload buffer ([`Upload::bricks`]).
pub fn brick_block(edge: u32, texel: u32) -> u64 {
    u64::from(brick_rows(edge, texel).1) * u64::from(edge) * u64::from(edge)
}

/// The upload bytes `bricks` bricks of `edge`³ `texel`-byte texels take ([`Upload::bricks`]).
pub fn bricks_bytes(bricks: u64, edge: u32, texel: u32) -> u64 {
    bricks.div_ceil(u64::from(brick_rows(edge, texel).0)) * brick_block(edge, texel)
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

#[cfg(test)]
#[path = "upload_ring_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "upload_ring_indep_tests.rs"]
mod indep_tests;
