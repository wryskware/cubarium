//! FINISH-ASIDE (independent test pass): encoders finished on helper threads, at the device
//! level, through the interfaces the free camera submits with (`FinishAside`, `PictureFinish`,
//! `ReadbackRing::submit_parts_timed`, the hand-over's `HandedCopy`). Expectations come from the
//! package's requirements, not from the code:
//! - 3: a fault raised only inside a helper's finish comes back with that part; it never
//!   reaches the device's uncaptured-error handler; the frame takes today's fault path
//!   (nothing of it reaches the GPU) and the next frame draws; out of memory wins over
//!   validation, as one scope over all of the picture's work would have reported;
//! - 4: with no helper ever started every finish completes on the calling thread; a part
//!   handed aside and dropped unjoined leaves no helper holding its encoder;
//! - 8: on the hand-over path the parts reach the GPU ahead of the frame's last part and its
//!   copy, in recording order.
//!
//! Oracles: pictures whose every byte is known (rows painted from buffers of one colour, in an
//! order that shows in the result); the device's uncaptured-error list (`Gpu::take_errors`);
//! the allocator's report by label (what a held encoder keeps alive), checked against a
//! thread of the test's own that holds an encoder. GPU tests skip without a device.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::memory::GpuFault;
use crate::wgpu_backend::{Gpu, ReadbackRing};
use std::time::Duration;

fn gpu() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

/// The test picture: 64 texels a row (256 bytes, a whole copy row), four rows.
const SIZE: (u32, u32) = (64, 4);
const ROW: u32 = 4 * SIZE.0;

const RED: [u8; 4] = [200, 10, 10, 255];
const GREEN: [u8; 4] = [10, 200, 10, 255];
const BLUE: [u8; 4] = [10, 10, 200, 255];
const GREY: [u8; 4] = [90, 90, 90, 255];

fn picture(gpu: &Gpu) -> wgpu::Texture {
    gpu.texture(
        "finish aside indep picture",
        wgpu::Extent3d { width: SIZE.0, height: SIZE.1, depth_or_array_layers: 1 },
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
    )
}

/// `rows` rows of one colour, as a copy source.
fn paint_source(gpu: &Gpu, colour: [u8; 4], rows: u32) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    let bytes: Vec<u8> = (0..ROW * rows / 4).flat_map(|_| colour).collect();
    gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("finish aside indep paint"),
        contents: &bytes,
        usage: wgpu::BufferUsages::COPY_SRC,
    })
}

/// Rows `y0..y0 + rows` of `texture` painted `colour` (recorded into `encoder`).
fn paint(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture, colour: [u8; 4], y0: u32, rows: u32) {
    let src = paint_source(gpu, colour, rows);
    encoder.copy_buffer_to_texture(
        wgpu::TexelCopyBufferInfo {
            buffer: &src,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW), rows_per_image: Some(rows) },
        },
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: y0, z: 0 }, aspect: wgpu::TextureAspect::All },
        wgpu::Extent3d { width: SIZE.0, height: rows, depth_or_array_layers: 1 },
    );
}

/// The picture whose row `y` is `rows[y]`, tight.
fn expected(rows: [[u8; 4]; SIZE.1 as usize]) -> Vec<u8> {
    rows.iter().flat_map(|c| (0..SIZE.0).flat_map(move |_| *c)).collect()
}

/// An encoder that records without complaint and is refused only when finished: a copy out of
/// a buffer made without COPY_SRC (wgpu validates a copy's usages when it encodes, at finish).
fn refused_at_finish(gpu: &Gpu) -> wgpu::CommandEncoder {
    let src = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("finish aside indep refused source"),
        size: 256,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let dst = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("finish aside indep refused destination"),
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut e = gpu.encoder("finish aside indep refused");
    e.copy_buffer_to_buffer(&src, 0, &dst, 0, 256);
    e
}

/// Drain `ring`: each frame delivered, in order (tag, tight bytes, handed over).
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

/// What one run of [`faulted_frames`] saw.
#[derive(Debug, PartialEq)]
struct FaultRun {
    /// The valid frame before the fault, read back.
    before: Vec<u8>,
    /// The faulted frame: what its check was handed by the helpers' finishes, what its own
    /// frame scope caught on the calling thread, and whether `submit_parts_timed` returned an
    /// error and left nothing in flight.
    handed: Option<GpuFault>,
    own_scope: Option<GpuFault>,
    refused: bool,
    in_flight_after: usize,
    /// A frame of the last part alone just after: what the picture holds.
    after: Vec<u8>,
    /// The next frame with a part aside, read back.
    next: Vec<u8>,
    /// Errors left to the device's handler over the run.
    errors: Vec<String>,
    /// The faulted frame's finishes: aside and here.
    meter: (u32, u32),
}

/// Four frames through one read-back ring, recorded as the free camera records them (a frame
/// scope open from the first command; the earlier parts handed to `pf`, the last part and the
/// read-back copy finished by the ring; the check refuses the frame on any fault, the frame
/// scope's first):
/// 1. one part paints the picture red;
/// 2. one part paints it green, and a second part holds a copy refused only at its finish;
/// 3. a last part alone (nothing painted): the picture as the GPU holds it;
/// 4. one part paints it blue.
fn faulted_frames(gpu: &Gpu, pf: &mut PictureFinish) -> FaultRun {
    gpu.take_errors();
    let texture = picture(gpu);
    let mut ring = ReadbackRing::new(gpu, SIZE, 2).unwrap();
    let refuse = |fault: Option<GpuFault>| fault.map_or(Ok(()), |f| Err(anyhow::anyhow!("{f}")));

    let frame = gpu.fault_scope();
    let mut part = gpu.encoder("finish aside indep part");
    paint(gpu, &mut part, &texture, RED, 0, SIZE.1);
    let parts = vec![pf.finish(part)];
    let ok = ring
        .submit_parts_timed(gpu, gpu.encoder("finish aside indep last"), parts, Some(&mut pf.meter), &texture, 1, None, |aside| {
            refuse(GpuFault::first_of([frame.end(), aside]))
        })
        .expect("the valid frame");
    assert!(ok, "the valid frame had no room");
    let before = drain(gpu, &mut ring).pop().expect("the valid frame delivered").1;

    pf.meter = FinishMeter::default();
    let frame = gpu.fault_scope();
    let mut part = gpu.encoder("finish aside indep part");
    paint(gpu, &mut part, &texture, GREEN, 0, SIZE.1);
    let parts = vec![pf.finish(part), pf.finish(refused_at_finish(gpu))];
    let mut seen = (None, None);
    let result = ring.submit_parts_timed(gpu, gpu.encoder("finish aside indep last"), parts, Some(&mut pf.meter), &texture, 2, None, |aside| {
        let own = frame.end();
        seen = (aside.clone(), own.clone());
        refuse(GpuFault::first_of([own, aside]))
    });
    let meter = (pf.meter.aside, pf.meter.here);
    let in_flight_after = ring.in_flight();

    let ok = ring.submit(gpu, gpu.encoder("finish aside indep last alone"), &texture, 3).expect("the frame after the fault");
    assert!(ok, "the frame after the fault had no room");
    let after = drain(gpu, &mut ring).pop().expect("the frame after the fault delivered").1;

    pf.meter = FinishMeter::default();
    let frame = gpu.fault_scope();
    let mut part = gpu.encoder("finish aside indep part");
    paint(gpu, &mut part, &texture, BLUE, 0, SIZE.1);
    let parts = vec![pf.finish(part)];
    let ok = ring
        .submit_parts_timed(gpu, gpu.encoder("finish aside indep last"), parts, Some(&mut pf.meter), &texture, 4, None, |aside| {
            refuse(GpuFault::first_of([frame.end(), aside]))
        })
        .expect("the next frame");
    assert!(ok, "the next frame had no room");
    let next = drain(gpu, &mut ring).pop().expect("the next frame delivered").1;

    FaultRun {
        before,
        handed: seen.0,
        own_scope: seen.1,
        refused: result.is_err(),
        in_flight_after,
        after,
        next,
        errors: gpu.take_errors(),
        meter,
    }
}

/// **A fault raised only inside a helper's finish comes back with its part, the frame takes
/// today's fault path, and the next frame draws.** Two helpers finish a frame's two parts: one
/// paints the picture green, the other holds a copy refused only when finished. The check is
/// handed a validation fault (not out of memory) while the frame's own scope on the calling
/// thread caught nothing (so the fault was the helper's alone); the frame is refused, nothing
/// is in flight, and the picture read straight after is still the red of the frame before:
/// the valid green part did not reach the GPU either. The next frame's part paints blue and
/// is read back blue; nothing reached the device's handler. The same frames finished on the
/// calling thread (no helpers: today's path) give the same pictures and the same refusal,
/// the fault then caught by the frame's own scope. Rejects a helper's fault lost (a frame
/// submitted with an invalid part: wgpu refuses it and reports to the handler), the valid
/// parts of a refused frame submitted alone, a fault sent to the handler, and a helper left
/// unable to finish the next frame.
#[test]
fn a_fault_raised_only_in_a_helpers_finish_refuses_the_whole_frame_and_the_next_draws() {
    let Some(gpu) = gpu() else { return };
    // Fixture: the refused copy raises nothing while it is recorded.
    let (encoder, at_record) = gpu.scoped(|| refused_at_finish(&gpu));
    assert!(at_record.is_none(), "fixture: the copy was refused while recorded: {at_record:?}");
    drop(encoder);

    let mut aside = PictureFinish::new(Some(FinishAside::spawn(&gpu.device, HELPERS)));
    let on = faulted_frames(&gpu, &mut aside);
    let mut here = PictureFinish::new(None);
    let off = faulted_frames(&gpu, &mut here);

    let red = expected([RED; 4]);
    for (what, run) in [("aside", &on), ("here", &off)] {
        assert_eq!(run.errors, Vec::<String>::new(), "{what}: errors reached the device's handler");
        assert_eq!(run.before, red, "{what}: the valid frame before the fault");
        assert!(run.refused, "{what}: the faulted frame was not refused");
        assert_eq!(run.in_flight_after, 0, "{what}: the refused frame left a frame in flight");
        assert_eq!(run.after, red, "{what}: part of the refused frame reached the GPU (the picture is no longer the frame before's)");
        assert_eq!(run.next, expected([BLUE; 4]), "{what}: the frame after the fault");
    }
    let handed = on.handed.clone().expect("aside: the helper's fault was not handed to the check");
    assert!(matches!(handed, GpuFault::Validation(_)), "aside: the refused copy came back as {handed:?}");
    assert_eq!(on.own_scope, None, "fixture: the calling thread raised something itself, so the fault was not the helper's alone");
    assert_eq!(on.meter, (2, 1), "aside: the faulted frame's two parts finished on helpers and its last part here");
    let caught = off.own_scope.clone().expect("here: the frame scope caught nothing for the refused copy");
    assert_eq!(off.handed, None, "here: no helper, yet a fault was handed over");
    assert_eq!(handed, caught, "the helper's fault is not what the calling thread's scope catches for the same copy");
}

/// **Out of memory wins over validation, and among faults of one kind the first raised wins,
/// across a helper's finishes and the faults the picture thread keeps** (`PictureFinish`): what
/// one scope over the whole picture, in the order raised, would report. Kept faults alone
/// (validation, out of memory, validation, out of memory) give the first out of memory; two
/// validation faults the first; taking empties it. With a real helper fault (the copy refused
/// at finish, joined in order): out of memory noted before it or after it still wins; a
/// validation fault noted after it loses to it, one noted before it wins. Rejects a picture
/// keeping the last fault, a validation fault replacing an out of memory, and a fault kept
/// across `take_fault`.
#[test]
fn a_pictures_faults_keep_out_of_memory_first_then_the_earliest() {
    let v = |s: &str| Some(GpuFault::Validation(s.into()));
    let o = |s: &str| Some(GpuFault::OutOfMemory(s.into()));
    let mut pf = PictureFinish::new(None);
    for f in [v("first"), None, o("oom 1"), v("later"), o("oom 2")] {
        pf.note(f);
    }
    assert_eq!(pf.take_fault(), o("oom 1"));
    assert_eq!(pf.take_fault(), None, "a fault kept after it was taken");
    pf.note(v("a"));
    pf.note(v("b"));
    assert_eq!(pf.take_fault(), v("a"));

    let Some(gpu) = gpu() else { return };
    let mut pf = PictureFinish::new(Some(FinishAside::spawn(&gpu.device, HELPERS)));
    let helper = |pf: &mut PictureFinish| {
        let part = pf.finish(refused_at_finish(&gpu));
        assert!(part.is_aside());
        drop(pf.join(part));
    };
    pf.note(o("before"));
    helper(&mut pf);
    assert_eq!(pf.take_fault(), o("before"), "out of memory before a helper's validation fault");
    helper(&mut pf);
    pf.note(o("after"));
    assert_eq!(pf.take_fault(), o("after"), "out of memory after a helper's validation fault");
    helper(&mut pf);
    pf.note(v("after"));
    let kept = pf.take_fault().expect("a helper's fault kept");
    assert!(matches!(&kept, GpuFault::Validation(m) if m != "after"), "a later validation fault replaced the helper's: {kept:?}");
    pf.note(v("before"));
    helper(&mut pf);
    assert_eq!(pf.take_fault(), v("before"), "a helper's later validation fault replaced an earlier one");
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "a helper's fault reached the device's handler");
}

/// **With no helper ever started every finish completes on the calling thread.** Helpers
/// spawned with none to start: none running, the encoder finished here at once (not aside),
/// counted as the caller's, and its buffer paints what was recorded.
#[test]
fn with_no_helper_started_every_finish_is_the_callers() {
    let Some(gpu) = gpu() else { return };
    let aside = FinishAside::spawn(&gpu.device, 0);
    assert_eq!(aside.helpers(), 0);
    let texture = picture(&gpu);
    let mut part = gpu.encoder("finish aside indep part");
    paint(&gpu, &mut part, &texture, GREY, 0, SIZE.1);
    let finishing = aside.finish(part);
    assert!(!finishing.is_aside(), "a finish went aside with no helper started");
    let mut meter = FinishMeter::default();
    let done = finishing.join(&mut meter);
    assert!(done.fault.is_none());
    assert_eq!((meter.aside, meter.here), (0, 1));
    let mut ring = ReadbackRing::new(&gpu, SIZE, 1).unwrap();
    gpu.queue.submit([done.commands]);
    assert!(ring.submit(&gpu, gpu.encoder("finish aside indep last alone"), &texture, 1).unwrap());
    assert_eq!(drain(&gpu, &mut ring).pop().unwrap().1, expected([GREY; 4]));
    assert_eq!(gpu.take_errors(), Vec::<String>::new());
}

/// Live allocations of `label` by the allocator's report.
fn live(gpu: &Gpu, label: &str) -> u32 {
    gpu.memory_report().expect("the allocator keeps a report").count_of(label)
}

/// An encoder of many small copies between two 1 MiB buffers labelled `label`, the test's
/// handles to them dropped: only the encoder keeps them alive.
fn holding(gpu: &Gpu, label: &str) -> wgpu::CommandEncoder {
    let make = |usage| {
        gpu.buffer(&wgpu::BufferDescriptor { label: Some(label), size: 1 << 20, usage, mapped_at_creation: false })
    };
    let (src, dst) = (make(wgpu::BufferUsages::COPY_SRC), make(wgpu::BufferUsages::COPY_DST));
    let mut encoder = gpu.encoder("finish aside indep held");
    for i in 0..4096u64 {
        encoder.copy_buffer_to_buffer(&src, (i % 256) * 4096, &dst, ((i * 7) % 256) * 4096, 4096);
    }
    assert_eq!(live(gpu, label), 2, "fixture: the allocator does not list the encoder's buffers");
    encoder
}

/// **A part handed aside and then abandoned (dropped unjoined, as a picture that stops between
/// handing a part over and joining it) leaves no helper holding its encoder once the drop
/// returns.** The oracle is what the encoder keeps alive: two buffers only it references. The
/// fixture shows the oracle sees a held encoder: a thread of the test's own holding one keeps
/// both buffers live, and they go as soon as it lets go. Then the same with a helper: once the
/// abandoned part is dropped, neither buffer is live, both helpers are still running and
/// finish the next picture's part. Rejects a drop that returns while a helper still holds (or
/// is still finishing) the encoder, or a buffer kept with a reply nobody reads.
#[test]
fn an_abandoned_part_leaves_no_helper_holding_its_encoder() {
    let Some(gpu) = gpu() else { return };
    if gpu.memory_report().is_none() {
        eprintln!("skipped: the backend keeps no allocator report");
        return;
    }
    let label = "finish aside indep held buffers";
    let encoder = holding(&gpu, label);
    let (hold, release) = std::sync::mpsc::channel::<()>();
    let (held_tx, held) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let kept = encoder;
        held_tx.send(()).unwrap();
        let _ = release.recv_timeout(Duration::from_secs(30));
        drop(kept);
    });
    held.recv_timeout(Duration::from_secs(30)).expect("the holder took the encoder");
    assert_eq!(live(&gpu, label), 2, "fixture: a thread holding the encoder does not keep its buffers live");
    hold.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(live(&gpu, label), 0, "fixture: the buffers outlive the encoder that held them");

    let aside = FinishAside::spawn(&gpu.device, HELPERS);
    for round in 0..3 {
        let part = aside.finish(holding(&gpu, label));
        assert!(part.is_aside(), "round {round}: the part did not go aside");
        drop(part);
        assert_eq!(live(&gpu, label), 0, "round {round}: a helper still holds the abandoned part's encoder after its drop returned");
    }
    assert_eq!(aside.helpers(), HELPERS, "a helper ended over the abandoned parts");
    let texture = picture(&gpu);
    let mut part = gpu.encoder("finish aside indep part");
    paint(&gpu, &mut part, &texture, GREY, 0, SIZE.1);
    let mut meter = FinishMeter::default();
    let done = aside.finish(part).join(&mut meter);
    assert_eq!(meter.aside, 1);
    gpu.queue.submit([done.commands]);
    let mut ring = ReadbackRing::new(&gpu, SIZE, 1).unwrap();
    assert!(ring.submit(&gpu, gpu.encoder("finish aside indep last alone"), &texture, 1).unwrap());
    assert_eq!(drain(&gpu, &mut ring).pop().unwrap().1, expected([GREY; 4]));
    assert_eq!(gpu.take_errors(), Vec::<String>::new());
}

/// FRAME-HANDOFF: the hand-over path (`HandedCopy::submit_timed`).
#[cfg(feature = "frame-handoff")]
mod handed {
    use super::*;
    use crate::handoff::{FrameHandoff, HandedCopy, InUse, SlotRing, SlotTicket};
    use std::sync::atomic::AtomicU32;
    use std::sync::{Arc, Mutex};

    /// A hand-over that takes every frame, copying it into a buffer of its own (the
    /// hand-over's pixels), and reads nothing back.
    struct Taker {
        slots: Arc<Mutex<SlotRing>>,
        in_use: Arc<AtomicU32>,
        copies: Mutex<Vec<wgpu::Buffer>>,
    }

    impl Taker {
        fn new() -> Arc<Taker> {
            Arc::new(Taker { slots: Arc::new(Mutex::new(SlotRing::new(8))), in_use: Default::default(), copies: Default::default() })
        }

        /// The `k`th frame taken, tight.
        fn copy(&self, gpu: &Gpu, k: usize) -> Vec<u8> {
            let buffer = self.copies.lock().unwrap()[k].clone();
            let slice = buffer.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            gpu.wait(None, Duration::from_secs(10)).expect("map the hand-over's copy");
            let out = slice.get_mapped_range().expect("mapped").to_vec();
            buffer.unmap();
            out
        }
    }

    impl FrameHandoff for Taker {
        fn has_room(&self, _: (u32, u32)) -> bool {
            true
        }
        fn begin(&self, gpu: &Gpu, frame: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            let (slot, serial) = self.slots.lock().unwrap().begin()?;
            let ticket = Arc::new(SlotTicket::new(self.slots.clone(), 1, slot, serial, SIZE));
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("finish aside indep hand-over copy"),
                size: u64::from(ROW * SIZE.1),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut copy = gpu.encoder("finish aside indep hand-over copy");
            copy.copy_texture_to_buffer(
                frame.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW), rows_per_image: Some(SIZE.1) },
                },
                frame.size(),
            );
            self.copies.lock().unwrap().push(buffer);
            let handed = HandedCopy::new(
                gpu.device.clone(),
                gpu.queue.clone(),
                gpu.encoder("finish aside indep hand-over layout").finish(),
                copy.finish(),
                InUse::take(&self.in_use),
            );
            Some((handed, ticket))
        }
        fn also_read_back(&self) -> bool {
            false
        }
    }

    /// Two frames handed over: each painted in three parts (red over the whole picture, green
    /// over its top two rows, both earlier parts; then blue over its last row in the last
    /// part), the second's colours turned. Each frame's own colours, and the hand-over's copy.
    fn handed_frames(gpu: &Gpu, pf: &mut PictureFinish) -> (Vec<Vec<u8>>, Vec<FinishMeter>) {
        let texture = picture(gpu);
        let taker = Taker::new();
        let mut ring = ReadbackRing::new(gpu, SIZE, 2).unwrap();
        ring.set_handoff(Some(taker.clone()));
        let mut meters = Vec::new();
        for (tag, [a, b, c]) in [[RED, GREEN, BLUE], [GREEN, BLUE, RED]].into_iter().enumerate() {
            pf.meter = FinishMeter::default();
            let frame = gpu.fault_scope();
            let mut first = gpu.encoder("finish aside indep part");
            paint(gpu, &mut first, &texture, a, 0, SIZE.1);
            let first = pf.finish(first);
            let mut second = gpu.encoder("finish aside indep part");
            paint(gpu, &mut second, &texture, b, 0, 2);
            let second = pf.finish(second);
            let mut last = gpu.encoder("finish aside indep last");
            paint(gpu, &mut last, &texture, c, SIZE.1 - 1, 1);
            let ok = ring
                .submit_parts_timed(gpu, last, vec![first, second], Some(&mut pf.meter), &texture, tag as u64, None, |aside| {
                    GpuFault::first_of([frame.end(), aside]).map_or(Ok(()), |f| Err(anyhow::anyhow!("{f}")))
                })
                .expect("a handed frame");
            assert!(ok, "frame {tag}: no room");
            meters.push(pf.meter);
            let got = drain(gpu, &mut ring);
            assert_eq!(got.len(), 1, "frame {tag} delivered once");
            assert!(got[0].2 && got[0].1.is_empty(), "frame {tag}: not handed over, or read back as well");
        }
        ((0..2).map(|k| taker.copy(gpu, k)).collect(), meters)
    }

    /// **On the hand-over path a frame's earlier parts reach the GPU ahead of its last part
    /// and the hand-over's copy, in recording order, whether a helper or the calling thread
    /// finished them.** Each frame's hand-over copy is its three paints in order: the top two
    /// rows the second part's colour, the third row the first's, the last row the last part's.
    /// Rejects parts submitted after the last part or the copy (the copy would miss them), out
    /// of order (the first part's colour over the top rows), or lost.
    #[test]
    fn the_handed_frame_takes_its_parts_ahead_of_its_last_part_and_copy() {
        let Some(gpu) = gpu() else { return };
        let want = vec![expected([GREEN, GREEN, RED, BLUE]), expected([BLUE, BLUE, GREEN, RED])];
        let mut aside = PictureFinish::new(Some(FinishAside::spawn(&gpu.device, HELPERS)));
        let (on, meters) = handed_frames(&gpu, &mut aside);
        let mut here = PictureFinish::new(None);
        let (off, _) = handed_frames(&gpu, &mut here);
        assert_eq!(off, want, "today's path: the hand-over's copies");
        assert_eq!(on, want, "parts finished aside: the hand-over's copies");
        for (i, m) in meters.iter().enumerate() {
            assert_eq!((m.aside, m.here), (2, 1), "frame {i}: the two earlier parts aside, the last here");
        }
        assert_eq!(gpu.take_errors(), Vec::<String>::new());
    }
}
