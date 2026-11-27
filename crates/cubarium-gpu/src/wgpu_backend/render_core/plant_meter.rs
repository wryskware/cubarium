//! Opt-in lab timestamps. Read asynchronously on the same submission as the work.
use super::Gpu;
use std::sync::OnceLock;

pub(super) struct Sample {
    queries: wgpu::QuerySet,
    label: &'static str,
}

impl Sample {
    pub fn begin(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, label: &'static str) -> Option<Self> {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        if !*ENABLED.get_or_init(|| std::env::var_os("CUBARIUM_PLANT_TIMES").is_some()) ||
            !gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS) { return None; }
        let queries = gpu.query_set(&wgpu::QuerySetDescriptor { label: Some(label), ty: wgpu::QueryType::Timestamp, count: 2 });
        encoder.write_timestamp(&queries, 0);
        Some(Self { queries, label })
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
        encoder.map_buffer_on_submit(&read,wgpu::MapMode::Read,..,move |result| {
            if result.is_ok() && let Ok(view) = buf.slice(..).get_mapped_range() {
                let t: &[u64] = bytemuck::cast_slice(&view);
                eprintln!("PLANT_GPU {label} {:.6} {items}",t[1].saturating_sub(t[0]) as f64 * period);
                drop(view);
                buf.unmap();
            }
        });
    }
}
