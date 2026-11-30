//! Opt-in lab timestamps. Read asynchronously on the same submission as the work.
use super::Gpu;
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering}};
use std::time::Instant;

static FRAME: AtomicU64 = AtomicU64::new(0);

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("CUBARIUM_PLANT_TIMES").is_some())
}

pub(super) fn frame(previous: &mut Option<Instant>) {
    if enabled() {
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        let now = Instant::now();
        let ms = previous.replace(now).map_or(0.0, |t| now.duration_since(t).as_secs_f64() * 1000.0);
        eprintln!("PLANT_FRAME {frame} {ms:.6}");
    }
}

pub(super) fn storage(frame_upload: usize, resident: &[&wgpu::Buffer]) {
    if enabled() {
        let bytes: u64 = resident.iter().map(|b| b.size()).sum();
        let frame = FRAME.load(Ordering::Relaxed);
        eprintln!("PLANT_STORAGE {frame} {frame_upload} {bytes}");
    }
}

pub(super) struct Sample {
    queries: wgpu::QuerySet,
    label: &'static str,
    frame: u64,
}

impl Sample {
    pub fn begin(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, label: &'static str) -> Option<Self> {
        if !enabled() ||
            !gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS) { return None; }
        let queries = gpu.query_set(&wgpu::QuerySetDescriptor { label: Some(label), ty: wgpu::QueryType::Timestamp, count: 2 });
        encoder.write_timestamp(&queries, 0);
        Some(Self { queries, label, frame: FRAME.load(Ordering::Relaxed) })
    }

    pub fn finish(self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, items: usize) {
        encoder.write_timestamp(&self.queries, 1);
        let buffer = |usage| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(self.label), size: 16, usage, mapped_at_creation: false,
        });
        let times = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        encoder.resolve_query_set(&self.queries, 0..2, &times, 0);
        encoder.copy_buffer_to_buffer(&times,0,&read,0,16);
        let buf = read.clone();
        let period = f64::from(gpu.queue.get_timestamp_period()) * 1e-6;
        let label = self.label;
        let frame = self.frame;
        encoder.map_buffer_on_submit(&read,wgpu::MapMode::Read,..,move |result| {
            if result.is_ok() && let Ok(view) = buf.slice(..).get_mapped_range() {
                let t: &[u64] = bytemuck::cast_slice(&view);
                eprintln!("PLANT_GPU {label} {:.6} {items} {frame}",t[1].saturating_sub(t[0]) as f64 * period);
                drop(view);
                buf.unmap();
            }
        });
    }
}

/// APP-STALL-2: the presenter's CPU time per named part of the plant work, summed over a GPU
/// world frame and taken by its `feed_cpu` meter event ([`LifeFeed::take_cpu_parts`]). Only
/// under CUBARIUM_FRAME_LOG; otherwise a part costs one cached flag read.
pub(crate) fn parts_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FRAME_LOG").is_some())
}

thread_local! {
    static PARTS: std::cell::RefCell<Vec<(&'static str, f64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A timed part: its time is added to `name`'s sum when it drops.
pub(crate) struct Part(Option<(&'static str, Instant)>);

pub(crate) fn part(name: &'static str) -> Part {
    Part(parts_on().then(|| (name, Instant::now())))
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some((name, at)) = self.0.take() {
            let ms = at.elapsed().as_secs_f64() * 1e3;
            PARTS.with(|p| {
                let mut p = p.borrow_mut();
                match p.iter_mut().find(|e| e.0 == name) {
                    Some(e) => e.1 += ms,
                    None => p.push((name, ms)),
                }
            });
        }
    }
}

/// The parts summed since the last take, on this thread.
pub(crate) fn take_parts() -> Vec<(&'static str, f64)> {
    PARTS.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// FRAME-TAILS: a count beside the parts (named `#...`), summed like them.
pub(crate) fn count(name: &'static str, n: usize) {
    if !parts_on() || n == 0 {
        return;
    }
    PARTS.with(|p| {
        let mut p = p.borrow_mut();
        match p.iter_mut().find(|e| e.0 == name) {
            Some(e) => e.1 += n as f64,
            None => p.push((name, n as f64)),
        }
    });
}
