//! FINISH-ASIDE: the helpers that finish encoders (`finish_aside.rs`). Oracles: the same
//! commands finished on the calling thread inside its own fault scope; bytes copied by hand;
//! the device's uncaptured-error list (`Gpu::take_errors`), which a helper's fault must never
//! reach. GPU tests skip without a device.
use super::*;
use crate::wgpu_backend::Gpu;
use std::time::Duration;
use wgpu::util::DeviceExt;

fn gpu() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

const WORDS: u64 = 64;

/// A source of known words, and a destination that can be mapped.
fn buffers(gpu: &Gpu, src_usage: wgpu::BufferUsages) -> (wgpu::Buffer, wgpu::Buffer, Vec<u32>) {
    let words: Vec<u32> = (0..WORDS as u32).map(|i| i.wrapping_mul(2_654_435_761) ^ 0x5a5a).collect();
    let src = gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("finish aside source"),
        contents: bytemuck::cast_slice(&words),
        usage: src_usage,
    });
    let dst = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("finish aside destination"),
        size: WORDS * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    (src, dst, words)
}

fn read(gpu: &Gpu, dst: &wgpu::Buffer) -> Vec<u32> {
    let slice = dst.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(None, Duration::from_secs(10)).unwrap();
    let words = bytemuck::cast_slice::<u8, u32>(&slice.get_mapped_range().unwrap()[..]).to_vec();
    dst.unmap();
    words
}

/// **A helper's buffer does what the encoder recorded**, and counts as a helper's finish: a
/// copy of 64 known words finished on a helper, submitted here, reads back as the words.
#[test]
fn a_helper_finishes_what_was_recorded() {
    let Some(gpu) = gpu() else { return };
    let aside = FinishAside::spawn(&gpu.device, HELPERS);
    assert_eq!(aside.helpers(), HELPERS);
    let (src, dst, words) = buffers(&gpu, wgpu::BufferUsages::COPY_SRC);
    let mut encoder = gpu.encoder("finish aside copy");
    encoder.copy_buffer_to_buffer(&src, 0, &dst, 0, WORDS * 4);
    let finishing = aside.finish(encoder);
    assert!(finishing.is_aside(), "helpers running: the encoder went to one");
    let mut meter = FinishMeter::default();
    let done = finishing.join(&mut meter);
    assert!(done.fault.is_none());
    assert_eq!((meter.aside, meter.here, meter.aside_us().len()), (1, 0, 1));
    gpu.queue.submit([done.commands]);
    assert_eq!(read(&gpu, &dst), words);
    assert!(gpu.take_errors().is_empty());
}

/// **A fault raised in a helper's finish comes back with its buffer, as the caller's own scope
/// would have caught it, and never reaches the device's handler.** A copy from a buffer made
/// without COPY_SRC is refused only when the encoder is finished (wgpu encodes then). Finished
/// on a helper: a validation fault, the same text as the same commands finished on this thread
/// inside a fault scope; nothing in the uncaptured-error list either way.
#[test]
fn a_helpers_fault_comes_back_as_the_callers_scope_would_catch_it() {
    let Some(gpu) = gpu() else { return };
    let aside = FinishAside::spawn(&gpu.device, HELPERS);
    gpu.take_errors();
    let record = || {
        let (src, dst, _) = buffers(&gpu, wgpu::BufferUsages::STORAGE);
        let mut encoder = gpu.encoder("finish aside refused copy");
        encoder.copy_buffer_to_buffer(&src, 0, &dst, 0, WORDS * 4);
        encoder
    };
    // Recording raised nothing yet: the refusal is the finish's.
    let (encoder, at_record) = gpu.scoped(record);
    assert!(at_record.is_none(), "the copy was refused while recorded: {at_record:?}");
    let mut meter = FinishMeter::default();
    let aside_fault = aside.finish(encoder).join(&mut meter).fault;
    let (_, here_fault) = gpu.scoped(|| record().finish());
    let here_fault = here_fault.expect("finished here, the copy is refused");
    let aside_fault = aside_fault.expect("finished on a helper, the copy is refused and handed back");
    assert!(!aside_fault.out_of_memory());
    assert_eq!(aside_fault, here_fault, "the helper's fault is the one this thread's scope catches");
    assert_eq!(meter.aside, 1);
    assert!(gpu.take_errors().is_empty(), "a helper's fault reached the device's handler");
}

/// **Stopping the helpers with a finish under way joins them once it is done, and the finish
/// is not lost; later finishes are the caller's own.** An encoder of many small copies is
/// handed over and the helpers stopped at once: `stop` returns within a bound with no helper
/// left, the finish joins with its buffer, which does its copies; then `finish` finishes on
/// this thread.
#[test]
fn stopping_with_a_finish_under_way_joins_and_keeps_it() {
    let Some(gpu) = gpu() else { return };
    let aside = FinishAside::spawn(&gpu.device, HELPERS);
    let (src, dst, words) = buffers(&gpu, wgpu::BufferUsages::COPY_SRC);
    let mut encoder = gpu.encoder("finish aside many copies");
    for _ in 0..2_000 {
        for w in 0..WORDS {
            encoder.copy_buffer_to_buffer(&src, w * 4, &dst, w * 4, 4);
        }
    }
    let finishing = aside.finish(encoder);
    let at = Instant::now();
    aside.stop();
    assert!(at.elapsed() < Duration::from_secs(30), "stop took {:?}", at.elapsed());
    assert_eq!(aside.helpers(), 0, "a helper outlived stop");
    let mut meter = FinishMeter::default();
    let done = finishing.join(&mut meter);
    assert!(done.fault.is_none());
    gpu.queue.submit([done.commands]);
    assert_eq!(read(&gpu, &dst), words);
    let after = aside.finish(gpu.encoder("finish aside after stop"));
    assert!(!after.is_aside(), "with the helpers gone the caller finishes");
    after.join(&mut meter);
    assert_eq!((meter.aside, meter.here), (1, 1));
}

/// **The last handle dropped stops and joins the helpers**; a finishing dropped unjoined waits
/// for its helper rather than leaving it holding an encoder.
#[test]
fn the_last_handle_dropped_joins_the_helpers() {
    let Some(gpu) = gpu() else { return };
    let aside = FinishAside::spawn(&gpu.device, HELPERS);
    let other = aside.clone();
    drop(aside);
    assert_eq!(other.helpers(), HELPERS, "a handle still held keeps them");
    let mut encoder = gpu.encoder("finish aside dropped");
    encoder.clear_buffer(&buffers(&gpu, wgpu::BufferUsages::COPY_SRC).1, 0, None);
    drop(other.finish(encoder));
    let watch = Arc::downgrade(&other.0);
    drop(other);
    assert!(watch.upgrade().is_none(), "the helpers' state outlived its last handle");
}

/// A fault's kind and order: the first out of memory wins over any validation fault; among
/// validation faults the earliest.
#[test]
fn first_of_takes_out_of_memory_first_then_the_earliest() {
    let v = |s: &str| Some(GpuFault::Validation(s.into()));
    let o = |s: &str| Some(GpuFault::OutOfMemory(s.into()));
    assert_eq!(GpuFault::first_of([None, None]), None);
    assert_eq!(GpuFault::first_of([None, v("a"), v("b")]), v("a"));
    assert_eq!(GpuFault::first_of([v("a"), o("b"), o("c")]), o("b"));
    assert_eq!(GpuFault::first_of([o("a"), v("b")]), o("a"));
}
