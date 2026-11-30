//! VRAM: the read-back ring makes a slot's buffer only when a frame in it is read back, so a
//! ring whose frames the handoff takes holds none; a frame the handoff does not take (it
//! refused it, or it turned off mid-run) is read back whole, as before.
use std::sync::Arc;
#[cfg(feature = "frame-handoff")]
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Gpu, ReadbackRing};
use crate::handoff::{FrameHandoff, HandedCopy, SlotTicket};

const SIZE: (u32, u32) = (8, 4);

/// A small RGBA8 frame whose every byte is known: texel (x, y) is `[x, y, x ^ y, 200 + x]`.
fn frame(gpu: &Gpu) -> (wgpu::Texture, Vec<u8>) {
    let bytes: Vec<u8> = (0..SIZE.1)
        .flat_map(|y| (0..SIZE.0).flat_map(move |x| [x as u8, y as u8, (x ^ y) as u8, 200 + x as u8]))
        .collect();
    let extent = wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 };
    let texture = gpu.texture(
        "readback test frame",
        extent,
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    );
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * SIZE.0), rows_per_image: Some(SIZE.1) },
        extent,
    );
    (texture, bytes)
}

/// A handoff that takes no frame (each goes the CPU way), as when it turned itself off.
struct Refuses;

impl FrameHandoff for Refuses {
    fn has_room(&self, _: (u32, u32)) -> bool {
        true
    }
    fn begin(&self, _: &Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
        None
    }
    fn also_read_back(&self) -> bool {
        false
    }
}

/// Submit one frame and drain it: the rows delivered (bytes, and whether it was handed over).
fn one_frame(gpu: &Gpu, ring: &mut ReadbackRing, texture: &wgpu::Texture, tag: u64) -> (Vec<u8>, bool) {
    assert!(ring.submit(gpu, gpu.encoder("readback test"), texture, tag).expect("submit"), "the ring had room");
    let mut got = None;
    ring.drain_rows(gpu, |t, rows| {
        assert_eq!(t, tag);
        let mut bytes = Vec::new();
        rows.copy_into(&mut bytes);
        got = Some((bytes, rows.handoff.is_some()));
    })
    .expect("drain");
    got.expect("the frame was delivered")
}

#[test]
fn a_readback_ring_makes_a_slot_buffer_only_when_a_frame_is_read_back() {
    let Ok(gpu) = Gpu::open() else { return };
    let (texture, want) = frame(&gpu);
    let mut ring = ReadbackRing::new(&gpu, SIZE, 2).expect("ring");
    assert_eq!(ring.buffers_made(), 0, "a new ring holds no read-back buffer");

    // A handoff that takes nothing: every frame is read back, its bytes whole.
    ring.set_handoff(Some(Arc::new(Refuses)));
    let (bytes, handed) = one_frame(&gpu, &mut ring, &texture, 1);
    assert!(!handed);
    assert_eq!(bytes, want, "the frame the handoff did not take is read back whole");
    assert_eq!(ring.buffers_made(), 1, "one slot read back: one buffer");
    // The drained slot is reused: no second buffer for a second frame in turn.
    assert_eq!(one_frame(&gpu, &mut ring, &texture, 2).0, want);
    assert_eq!(ring.buffers_made(), 1);
    // Two in flight at once take both slots.
    for tag in [3, 4] {
        assert!(ring.submit(&gpu, gpu.encoder("readback test"), &texture, tag).unwrap());
    }
    assert_eq!(ring.buffers_made(), 2);
    let mut n = 0;
    ring.drain(&gpu, |_, b| {
        assert_eq!(b, &want[..]);
        n += 1;
    })
    .unwrap();
    assert_eq!(n, 2);

    // No handoff at all: as before, read back.
    let mut plain = ReadbackRing::new(&gpu, SIZE, 1).unwrap();
    assert_eq!(one_frame(&gpu, &mut plain, &texture, 9).0, want);
    assert_eq!(plain.buffers_made(), 1);
    assert!(gpu.take_errors().is_empty());
}

/// A handoff that hands every frame over while `taking`, with a real (empty) copy submitted
/// after the frame's own commands; off, it takes none (the handoff turned off mid-run).
#[cfg(feature = "frame-handoff")]
struct Takes {
    taking: AtomicBool,
    slots: Arc<std::sync::Mutex<crate::handoff::SlotRing>>,
    in_use: Arc<std::sync::atomic::AtomicU32>,
}

#[cfg(feature = "frame-handoff")]
impl FrameHandoff for Takes {
    fn has_room(&self, _: (u32, u32)) -> bool {
        true
    }
    fn begin(&self, gpu: &Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
        if !self.taking.load(Ordering::Acquire) {
            return None;
        }
        let (slot, serial) = self.slots.lock().unwrap().begin()?;
        let ticket = Arc::new(SlotTicket::new(self.slots.clone(), 1, slot, serial, SIZE));
        let empty = || gpu.encoder("handoff test copy").finish();
        let copy = HandedCopy::new(
            gpu.device.clone(),
            gpu.queue.clone(),
            empty(),
            empty(),
            crate::handoff::InUse::take(&self.in_use),
        );
        Some((copy, ticket))
    }
    fn also_read_back(&self) -> bool {
        false
    }
}

#[cfg(feature = "frame-handoff")]
#[test]
fn a_readback_ring_whose_frames_the_handoff_takes_holds_no_buffer_until_the_handoff_turns_off() {
    let Ok(gpu) = Gpu::open() else { return };
    let (texture, want) = frame(&gpu);
    let handoff = Arc::new(Takes {
        taking: AtomicBool::new(true),
        // Four slots for three frames: the app never has to give one back here.
        slots: Arc::new(std::sync::Mutex::new(crate::handoff::SlotRing::new(4))),
        in_use: Default::default(),
    });
    let mut ring = ReadbackRing::new(&gpu, SIZE, 2).unwrap();
    ring.set_handoff(Some(handoff.clone()));
    for tag in 1..=3 {
        let (bytes, handed) = one_frame(&gpu, &mut ring, &texture, tag);
        assert!(handed && bytes.is_empty(), "frame {tag} was handed over, not read back");
    }
    assert_eq!(ring.buffers_made(), 0, "every frame handed over: no read-back buffer");

    // The handoff turns off mid-run: the next frame goes the CPU way, read back whole.
    handoff.taking.store(false, Ordering::Release);
    let (bytes, handed) = one_frame(&gpu, &mut ring, &texture, 4);
    assert!(!handed);
    assert_eq!(bytes, want, "after the handoff turned off the frame is read back whole");
    assert_eq!(ring.buffers_made(), 1);
    assert!(gpu.take_errors().is_empty());
}
