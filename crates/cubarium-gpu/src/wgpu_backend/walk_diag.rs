//! Fixed-walk sizing, enabled only by CUBARIUM_WALK_DIAG=1. An extra integer render
//! target records work without atomics or changing any of the picture's outputs.
#![forbid(unsafe_code)]

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::Gpu;

/// The fixed walk's per-pixel step counts from the latest diagnostic sample when
/// `CUBARIUM_WALK_DIAG=1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WalkDiagSample {
    pub pixels: u64,
    pub steps: u64,
    pub mean_steps: f64,
    pub p50_steps: u32,
    pub p95_steps: u32,
    pub p99_steps: u32,
    pub mean_empty_prefix: f64,
    pub unskipped_mean_steps: f64,
    pub unskipped_p99_steps: u32,
}

pub(super) struct WalkDiag {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    read: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<WalkDiagSample>>>,
    size: (u32, u32),
    stride: u32,
    calls: u64,
}

impl WalkDiag {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Self {
        let texture = gpu.texture(
            "walk diagnostic",
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rg32Uint,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&Default::default());
        let stride = (size.0 * 8).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("walk diagnostic readback"),
            size: u64::from(stride) * u64::from(size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Self {
            texture,
            view,
            read,
            ready: Arc::new(AtomicBool::new(true)),
            latest: Arc::new(Mutex::new(None)),
            size,
            stride,
            calls: 0,
        }
    }

    pub fn latest(&self) -> Option<WalkDiagSample> {
        self.latest.lock().ok().and_then(|s| *s)
    }

    /// Samples the first three frames and every 120th frame thereafter. Readback belongs
    /// to the encoder and is asynchronous; dropping an unsubmitted encoder cannot leave a
    /// map in flight.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, view: (i32, i32), s: u32) {
        let call = self.calls;
        self.calls += 1;
        if (call >= 3 && call % 120 != 0) || !self.ready.swap(false, Ordering::AcqRel) {
            return;
        }
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.stride),
                    rows_per_image: Some(self.size.1),
                },
            },
            wgpu::Extent3d {
                width: self.size.0,
                height: self.size.1,
                depth_or_array_layers: 1,
            },
        );
        let (buffer, ready, latest, size, stride) = (
            self.read.clone(),
            self.ready.clone(),
            self.latest.clone(),
            self.size,
            self.stride,
        );
        encoder.map_buffer_on_submit(&self.read, wgpu::MapMode::Read, .., move |result| {
            if result.is_ok() {
                if let Ok(bytes) = buffer.slice(..).get_mapped_range() {
                    let stats = summarize(&bytes, size, stride);
                    let sample = stats.sample();
                    if let Ok(mut slot) = latest.lock() {
                        *slot = Some(sample);
                    }
                    eprintln!("walk-diag: raster={}x{} s={s} view={},{} pixels={} steps={} empty_prefix={} mean_steps={:.6} mean_empty_prefix={:.6} p50_steps={} p95_steps={} p99_steps={} unskipped_mean_steps={:.6} unskipped_p99_steps={}",
                        size.0, size.1, view.0, view.1, sample.pixels, sample.steps, stats.prefix,
                        sample.mean_steps, sample.mean_empty_prefix,
                        sample.p50_steps, sample.p95_steps, sample.p99_steps,
                        sample.unskipped_mean_steps, sample.unskipped_p99_steps);
                    drop(bytes);
                    buffer.unmap();
                }
            } else {
                eprintln!("walk-diag: map failed: {result:?}");
            }
            ready.store(true, Ordering::Release);
        });
    }
}

#[derive(Default)]
struct Stats {
    pixels: u64,
    steps: u64,
    prefix: u64,
    unskipped_steps: u64,
    histogram: std::collections::BTreeMap<u32, u64>,
    unskipped_histogram: std::collections::BTreeMap<u32, u64>,
}
impl Stats {
    fn quantile(&self, percent: u64) -> u32 {
        Self::quantile_of(&self.histogram, self.pixels, percent)
    }

    fn unskipped_quantile(&self, percent: u64) -> u32 {
        Self::quantile_of(&self.unskipped_histogram, self.pixels, percent)
    }

    fn quantile_of(histogram: &std::collections::BTreeMap<u32, u64>, pixels: u64, percent: u64) -> u32 {
        let mut n = 0;
        for (&steps, &count) in histogram {
            n += count;
            if n >= (pixels * percent).div_ceil(100) {
                return steps;
            }
        }
        0
    }

    fn sample(&self) -> WalkDiagSample {
        let denom = (self.pixels.max(1)) as f64;
        WalkDiagSample {
            pixels: self.pixels,
            steps: self.steps,
            mean_steps: self.steps as f64 / denom,
            p50_steps: self.quantile(50),
            p95_steps: self.quantile(95),
            p99_steps: self.quantile(99),
            mean_empty_prefix: self.prefix as f64 / denom,
            unskipped_mean_steps: self.unskipped_steps as f64 / denom,
            unskipped_p99_steps: self.unskipped_quantile(99),
        }
    }
}
fn summarize(bytes: &[u8], size: (u32, u32), stride: u32) -> Stats {
    let mut stats = Stats::default();
    for row in bytes.chunks_exact(stride as usize).take(size.1 as usize) {
        for p in row[..size.0 as usize * 8].chunks_exact(8) {
            let steps = u32::from_le_bytes(p[..4].try_into().unwrap());
            let aux = u32::from_le_bytes(p[4..].try_into().unwrap());
            let prefix = aux & 0xffff;
            let skipped = aux >> 16;
            let unskipped = steps.saturating_add(skipped);
            stats.pixels += 1;
            stats.steps += u64::from(steps);
            stats.prefix += u64::from(prefix);
            stats.unskipped_steps += u64::from(unskipped);
            *stats.histogram.entry(steps).or_default() += 1;
            *stats.unskipped_histogram.entry(unskipped).or_default() += 1;
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::super::shader;
    use super::*;

    #[test]
    fn walk_diag_readback_counts_pixels_not_row_padding_and_does_not_overflow() {
        let mut bytes = vec![255; 512];
        for (offset, steps, aux) in [(0, u32::MAX, 2u32), (8, 4, (5u32 << 16) | 3), (256, 8, 0), (264, 0, 0)] {
            bytes[offset..offset + 4].copy_from_slice(&steps.to_le_bytes());
            bytes[offset + 4..offset + 8].copy_from_slice(&aux.to_le_bytes());
        }
        let stats = summarize(&bytes, (2, 2), 256);
        assert_eq!(stats.pixels, 4);
        assert_eq!(stats.steps, u64::from(u32::MAX) + 12);
        assert_eq!(stats.prefix, 5);
        assert_eq!((stats.quantile(50), stats.quantile(95), stats.quantile(99)), (4, u32::MAX, u32::MAX));
        let sample = stats.sample();
        assert_eq!(sample.p99_steps, u32::MAX);
        assert_eq!(stats.unskipped_steps, u64::from(u32::MAX) + 17);
    }

    #[test]
    fn walk_diag_composed_shader_still_specializes_and_inlines() {
        let source = shader::walk_diag_source(shader::compose("voxel.frag.wgsl").unwrap());
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        let keep = shader::parse_inline("glyph").unwrap();
        let names: Vec<_> = keep.iter().map(String::as_str).collect();
        for lit in [false, true] {
            let mut spec = shader::Specialization::default();
            spec.0[0] = lit;
            let constants = shader::constants(&module, spec).into_iter().collect();
            let resolved = super::super::inline::specialize(&module, &constants).unwrap();
            let (flat, info, _) = super::super::inline::inline_calls(&resolved, &names).unwrap();
            super::super::inline::write_spirv(
                &flat,
                &info,
                &Default::default(),
                &super::super::inline::spirv_options(true),
            )
            .unwrap();
        }
    }

    #[test]
    fn walk_diag_disabled_keeps_the_original_shader_source() {
        if !shader::walk_diag_enabled() {
            assert_eq!(
                shader::Shader::Voxel.runtime_source(),
                shader::compose("voxel.frag.wgsl").unwrap()
            );
        }
    }
}
