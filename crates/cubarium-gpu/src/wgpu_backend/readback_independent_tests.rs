//! VRAM-TESTS: independent checks of the read-back ring's buffers made on demand
//! (`ReadbackRing::submit_checked`). Contract (the package's words): a slot's buffer is made
//! the first time a frame in it is read back (the hand-over refused it, the hand-over is off or
//! verifying, or there is none), inside the caller's fault scope, and dropped if that scope
//! fails; while every frame is handed over no slot holds one; every frame that falls back is
//! read back whole. Oracles: frames whose every byte is known (each frame's differ, so a stale
//! slot or a frame delivered under another's tag shows); a hand-over whose copy lands in a
//! buffer of the test's own, read back to compare; the allocator's own report by label to
//! count the ring's buffers (not the ring's own counter alone).
#![forbid(unsafe_code)]

use std::sync::Arc;

use super::{Gpu, ReadbackRing};

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// Frame `n` of `size`: texel (x, y) is `[x, y, n, 255 - n]`, so every frame differs.
fn frame(gpu: &Gpu, size: (u32, u32), n: u8) -> (wgpu::Texture, Vec<u8>) {
    let bytes: Vec<u8> = (0..size.1).flat_map(|y| (0..size.0).flat_map(move |x| [x as u8, y as u8, n, 255 - n])).collect();
    let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
    let texture = gpu.texture(
        "readback independent frame",
        extent,
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    );
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * size.0), rows_per_image: Some(size.1) },
        extent,
    );
    (texture, bytes)
}

/// The ring buffers the device holds, by the allocator's report: (count, bytes).
fn held(gpu: &Gpu) -> (u32, u64) {
    let r = gpu.memory_report().expect("the allocator keeps a report on this backend");
    (r.count_of("readback"), r.bytes_of("readback"))
}

/// Bytes a ring slot of `size` needs: rows padded to 256 bytes.
fn slot_bytes(size: (u32, u32)) -> u64 {
    u64::from((4 * size.0).next_multiple_of(256)) * u64::from(size.1)
}

/// Drain the ring: each frame delivered, in order: (tag, tight bytes, handed over).
fn drain(gpu: &Gpu, ring: &mut ReadbackRing) -> Vec<(u64, Vec<u8>, bool)> {
    let mut got = Vec::new();
    ring.drain_rows(gpu, |tag, rows| {
        let mut bytes = Vec::new();
        rows.copy_into(&mut bytes);
        got.push((tag, bytes, rows.handoff.is_some()));
    })
    .expect("drain");
    got
}

/// A check that ends `scope`: an error if it caught anything.
fn ends(scope: super::memory::FaultScope) -> impl FnOnce() -> anyhow::Result<()> {
    move || scope.end().map_or(Ok(()), |f| Err(anyhow::anyhow!("{f}")))
}

/// **A fault at a slot's first read-back drops the buffer it made, and the next frame makes it
/// again and is read back whole; a refused frame in a slot that already has its buffer keeps
/// it.** The ring's buffer allocation is made to fail the way one the device cannot back does
/// (`Gpu::set_fail_hook` on the label "readback"), inside the caller's fault scope, which the
/// frame's check ends. Rejects a failed buffer kept (and then bound or mapped: a validation
/// error, or the next frame never delivered), a refused frame left in flight, and a buffer
/// dropped or made twice over frames that do not need it.
#[test]
fn a_fault_at_a_slots_first_read_back_drops_its_buffer_and_the_next_frame_makes_it_again() {
    let Some(gpu) = open() else { return };
    let size = (8, 4);
    let mut ring = ReadbackRing::new(&gpu, size, 2).expect("ring");
    let (first, _) = frame(&gpu, size, 1);
    gpu.set_fail_hook(Some(Arc::new(|_, label: &str, _| label == "readback")));
    let refused = ring.submit_checked(&gpu, gpu.encoder("readback independent"), &first, 1, ends(gpu.fault_scope()));
    gpu.set_fail_hook(None);
    assert!(refused.is_err(), "the fault at the first read-back was not reported");
    assert_eq!(ring.buffers_made(), 0, "the failed buffer was kept");
    assert_eq!(ring.in_flight(), 0, "the refused frame is in flight");
    assert_eq!(held(&gpu).0, 0, "the device holds a ring buffer after the fault");

    let (second, want) = frame(&gpu, size, 2);
    assert!(ring.submit_checked(&gpu, gpu.encoder("readback independent"), &second, 2, ends(gpu.fault_scope())).expect("the next frame"));
    assert_eq!(drain(&gpu, &mut ring), vec![(2, want, false)], "the next frame is not read back whole");
    assert_eq!(ring.buffers_made(), 1);
    let (count, bytes) = held(&gpu);
    assert!(count == 1 && bytes >= slot_bytes(size), "the device holds {count} ring buffers, {bytes} bytes");

    // A frame refused by its check in the slot that has its buffer: the buffer stays, and the
    // frame after it reuses it.
    let (third, _) = frame(&gpu, size, 3);
    let refused = ring.submit_checked(&gpu, gpu.encoder("readback independent"), &third, 3, || Err(anyhow::anyhow!("refused")));
    assert!(refused.is_err() && ring.in_flight() == 0);
    assert_eq!(ring.buffers_made(), 1, "a refused frame dropped a buffer made before it");
    let (fourth, want) = frame(&gpu, size, 4);
    assert!(ring.submit(&gpu, gpu.encoder("readback independent"), &fourth, 4).unwrap());
    assert_eq!(drain(&gpu, &mut ring), vec![(4, want, false)]);
    assert_eq!(held(&gpu).0, 1, "a second buffer for frames one at a time");
    assert!(gpu.take_errors().is_empty(), "errors outside the scopes: {:?}", gpu.take_errors());
}

/// **A resize between two read-back frames: the old ring's frame still in flight and the new
/// ring's frame are each read back whole at their own size.** The new size is odd (13 x 7:
/// 52-byte rows padded to 256), the old 8 x 4. Rejects a slot buffer sized from the tight row
/// (a validation error at the copy) or from another ring's size.
#[test]
fn a_resize_between_two_read_back_frames_reads_each_back_whole_at_its_own_size() {
    let Some(gpu) = open() else { return };
    let (a, b) = ((8, 4), (13, 7));
    let (tex_a, want_a) = frame(&gpu, a, 1);
    let (tex_b, want_b) = frame(&gpu, b, 2);
    let mut old = ReadbackRing::new(&gpu, a, 1).unwrap();
    assert!(old.submit(&gpu, gpu.encoder("readback independent"), &tex_a, 1).unwrap());
    let mut new = ReadbackRing::new(&gpu, b, 2).unwrap();
    assert!(new.submit(&gpu, gpu.encoder("readback independent"), &tex_b, 2).unwrap());
    assert_eq!(drain(&gpu, &mut new), vec![(2, want_b, false)]);
    assert_eq!(drain(&gpu, &mut old), vec![(1, want_a, false)]);
    let (count, bytes) = held(&gpu);
    assert!(count == 2 && bytes >= slot_bytes(a) + slot_bytes(b), "{count} ring buffers, {bytes} bytes");
    assert!(gpu.take_errors().is_empty());
}

#[cfg(feature = "frame-handoff")]
mod handed {
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicU32;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::handoff::{FrameHandoff, HandedCopy, InUse, SlotRing, SlotState, SlotTicket};

    /// A hand-over that takes or refuses each frame as its script says (in the order frames
    /// are begun), copying a frame it takes into a buffer of its own (the hand-over's pixels),
    /// and reading back every frame as well while `verify`.
    struct Scripted {
        takes: Mutex<VecDeque<bool>>,
        verify: bool,
        size: (u32, u32),
        slots: Arc<Mutex<SlotRing>>,
        in_use: Arc<AtomicU32>,
        copies: Mutex<Vec<wgpu::Buffer>>,
    }

    impl Scripted {
        fn new(takes: impl IntoIterator<Item = bool>, verify: bool, size: (u32, u32)) -> Arc<Self> {
            Arc::new(Self {
                takes: Mutex::new(takes.into_iter().collect()),
                verify,
                size,
                slots: Arc::new(Mutex::new(SlotRing::new(32))),
                in_use: Default::default(),
                copies: Default::default(),
            })
        }

        /// The `k`th frame taken, as its copy holds it (tight rows).
        fn copy(&self, gpu: &Gpu, k: usize) -> Vec<u8> {
            let buffer = self.copies.lock().unwrap()[k].clone();
            let slice = buffer.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            gpu.wait(None, std::time::Duration::from_secs(10)).expect("map the hand-over's copy");
            let row = 4 * self.size.0 as usize;
            let stride = row.next_multiple_of(256);
            let out = {
                let view = slice.get_mapped_range().expect("mapped");
                (0..self.size.1 as usize).flat_map(|y| view[y * stride..y * stride + row].to_vec()).collect()
            };
            buffer.unmap();
            out
        }
    }

    impl FrameHandoff for Scripted {
        fn has_room(&self, _: (u32, u32)) -> bool {
            true
        }
        fn begin(&self, gpu: &Gpu, frame: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            if !self.takes.lock().unwrap().pop_front().expect("a frame past the script") {
                return None;
            }
            let (slot, serial) = self.slots.lock().unwrap().begin()?;
            let ticket = Arc::new(SlotTicket::new(self.slots.clone(), 1, slot, serial, self.size));
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("hand-over copy (test)"),
                size: slot_bytes(self.size),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut copy = gpu.encoder("hand-over copy (test)");
            copy.copy_texture_to_buffer(
                frame.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some((4 * self.size.0).next_multiple_of(256)),
                        rows_per_image: Some(self.size.1),
                    },
                },
                frame.size(),
            );
            self.copies.lock().unwrap().push(buffer);
            let handed = HandedCopy::new(
                gpu.device.clone(),
                gpu.queue.clone(),
                gpu.encoder("hand-over layout (test)").finish(),
                copy.finish(),
                InUse::take(&self.in_use),
            );
            Some((handed, ticket))
        }
        fn also_read_back(&self) -> bool {
            self.verify
        }
    }

    /// **With the hand-over taking some frames and refusing others while three are in flight,
    /// every frame that falls back is read back whole, its pixels the hand-over's for the same
    /// frame, and no ring buffer exists until the first frame falls back.** Twelve frames, all
    /// different, in batches of three in flight: taken, taken, taken; taken, refused, taken;
    /// refused, refused, taken; refused, taken, refused. Every frame is delivered once, in
    /// order, under its own tag. Rejects a ring buffer made for a handed frame, a fallen-back
    /// frame read from a stale or another slot's buffer, and a slot whose buffer is not made
    /// when a frame first falls back in it.
    #[test]
    fn frames_taken_and_refused_while_in_flight_are_each_delivered_whole() {
        let Some(gpu) = open() else { return };
        let size = (8, 4);
        let script = [[true, true, true], [true, false, true], [false, false, true], [false, true, false]];
        let handoff = Scripted::new(script.iter().flatten().copied(), false, size);
        let mut ring = ReadbackRing::new(&gpu, size, 3).unwrap();
        ring.set_handoff(Some(handoff.clone()));
        let frames: Vec<_> = (1..=12u8).map(|n| frame(&gpu, size, n)).collect();
        let mut delivered = Vec::new();
        for (b, batch) in script.iter().enumerate() {
            for i in 0..3 {
                let tag = 3 * b + i + 1;
                assert!(ring.submit(&gpu, gpu.encoder("readback independent"), &frames[tag - 1].0, tag as u64).unwrap(), "frame {tag}: no room");
            }
            assert_eq!(ring.in_flight(), 3);
            delivered.extend(drain(&gpu, &mut ring));
            if batch.iter().all(|&t| t) {
                assert_eq!(ring.buffers_made(), 0, "batch {b}: every frame handed over, yet a ring buffer");
                assert_eq!(held(&gpu).0, 0, "batch {b}: every frame handed over, yet the device holds a ring buffer");
            }
        }
        assert_eq!(delivered.iter().map(|d| d.0).collect::<Vec<_>>(), (1..=12).collect::<Vec<u64>>(), "not every frame once, in order");
        let mut taken = 0;
        for ((tag, bytes, handed), take) in delivered.iter().zip(script.iter().flatten()) {
            let want = &frames[*tag as usize - 1].1;
            if *take {
                assert!(*handed && bytes.is_empty(), "frame {tag}: taken, but read back");
                assert_eq!(&handoff.copy(&gpu, taken), want, "frame {tag}: the hand-over's copy is not the frame");
                taken += 1;
            } else {
                assert!(!handed, "frame {tag}: refused, but delivered as handed over");
                assert_eq!(bytes, want, "frame {tag}: refused, and not read back whole");
            }
        }
        let made = ring.buffers_made();
        assert!((1..=3).contains(&made), "{made} ring buffers for 3 slots");
        assert_eq!(held(&gpu).0 as usize, made, "the device's ring buffers are not the ring's count");
        assert!(gpu.take_errors().is_empty());
    }

    /// **Verify mode from the first frame: every frame is handed over and read back whole, the
    /// ring buffer made at the first; a fault at that first read-back frees the hand-over's slot
    /// and drops the buffer, and the next frame succeeds.** Rejects a verifying ring that waits
    /// for a refusal before it makes its buffer (a frame handed over but not read back), a failed
    /// buffer kept, and a hand-over slot left taken by a frame never submitted.
    #[test]
    fn verify_mode_reads_every_frame_back_from_the_first_and_recovers_from_a_first_fault() {
        let Some(gpu) = open() else { return };
        let size = (13, 7);
        let handoff = Scripted::new([true; 4], true, size);
        let mut ring = ReadbackRing::new(&gpu, size, 2).unwrap();
        ring.set_handoff(Some(handoff.clone()));
        let frames: Vec<_> = (1..=4u8).map(|n| frame(&gpu, size, n)).collect();

        gpu.set_fail_hook(Some(Arc::new(|_, label: &str, _| label == "readback")));
        let refused = ring.submit_checked(&gpu, gpu.encoder("readback independent"), &frames[0].0, 1, ends(gpu.fault_scope()));
        gpu.set_fail_hook(None);
        assert!(refused.is_err(), "the fault at the first read-back was not reported");
        assert_eq!((ring.buffers_made(), ring.in_flight()), (0, 0), "the failed frame left a buffer or a frame in flight");
        assert_eq!(handoff.slots.lock().unwrap().state(0), Some(SlotState::Free), "the hand-over's slot is still taken");

        for tag in 2..=3u64 {
            assert!(ring.submit_checked(&gpu, gpu.encoder("readback independent"), &frames[tag as usize - 1].0, tag, ends(gpu.fault_scope())).unwrap());
            assert_eq!(ring.buffers_made(), tag as usize - 1, "frame {tag} in flight: its slot's buffer is not made");
        }
        let got = drain(&gpu, &mut ring);
        assert!(ring.submit(&gpu, gpu.encoder("readback independent"), &frames[3].0, 4).unwrap());
        let got: Vec<_> = got.into_iter().chain(drain(&gpu, &mut ring)).collect();
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), vec![2, 3, 4]);
        for (k, (tag, bytes, handed)) in got.iter().enumerate() {
            let want = &frames[*tag as usize - 1].1;
            assert!(*handed, "frame {tag}: not handed over in verify mode");
            assert_eq!(bytes, want, "frame {tag}: not read back whole in verify mode");
            // The first copy began was the faulted frame's, never submitted.
            assert_eq!(&handoff.copy(&gpu, k + 1), want, "frame {tag}: the hand-over's copy is not the frame");
        }
        assert_eq!(ring.buffers_made(), 2, "frames reusing a slot made another buffer");
        assert_eq!(held(&gpu).0, 2);
        assert!(gpu.take_errors().is_empty(), "errors outside the scopes: {:?}", gpu.take_errors());
    }
}
