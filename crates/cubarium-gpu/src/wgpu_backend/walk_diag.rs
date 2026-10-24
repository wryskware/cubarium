//! Fixed-walk sizing, enabled only by CUBARIUM_WALK_DIAG=1. An extra integer render
//! target records work without atomics or changing any of the picture's outputs.
#![forbid(unsafe_code)]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::Gpu;

pub(super) struct WalkDiag {
    texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    read: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    size: (u32, u32),
    stride: u32,
    remaining: u32,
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
            size,
            stride,
            remaining: 3,
        }
    }

    /// At most three frames per projection. Readback belongs to the encoder and is
    /// asynchronous; dropping an unsubmitted encoder cannot leave a map in flight.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder, view: (i32, i32), s: u32) {
        if self.remaining == 0 || !self.ready.swap(false, Ordering::AcqRel) {
            return;
        }
        self.remaining -= 1;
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
        let (buffer, ready, size, stride) = (
            self.read.clone(),
            self.ready.clone(),
            self.size,
            self.stride,
        );
        encoder.map_buffer_on_submit(&self.read, wgpu::MapMode::Read, .., move |result| {
            if result.is_ok() {
                if let Ok(bytes) = buffer.slice(..).get_mapped_range() {
                    let stats = summarize(&bytes, size, stride);
                    eprintln!("walk-diag: raster={}x{} s={s} view={},{} pixels={} steps={} empty_prefix={} mean_steps={:.6} mean_empty_prefix={:.6} p50_steps={} p95_steps={}",
                        size.0, size.1, view.0, view.1, stats.pixels, stats.steps, stats.prefix,
                        stats.steps as f64 / stats.pixels as f64, stats.prefix as f64 / stats.pixels as f64,
                        stats.quantile(50), stats.quantile(95));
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
    histogram: std::collections::BTreeMap<u32, u64>,
}
impl Stats {
    fn quantile(&self, percent: u64) -> u32 {
        let mut n = 0;
        for (&steps, &count) in &self.histogram {
            n += count;
            if n >= (self.pixels * percent).div_ceil(100) {
                return steps;
            }
        }
        0
    }
}
fn summarize(bytes: &[u8], size: (u32, u32), stride: u32) -> Stats {
    let mut stats = Stats::default();
    for row in bytes.chunks_exact(stride as usize).take(size.1 as usize) {
        for p in row[..size.0 as usize * 8].chunks_exact(8) {
            let steps = u32::from_le_bytes(p[..4].try_into().unwrap());
            let prefix = u32::from_le_bytes(p[4..].try_into().unwrap());
            stats.pixels += 1;
            stats.steps += u64::from(steps);
            stats.prefix += u64::from(prefix);
            *stats.histogram.entry(steps).or_default() += 1;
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
        for (offset, steps, prefix) in [(0, u32::MAX, 2u32), (8, 4, 3), (256, 8, 0), (264, 0, 0)] {
            bytes[offset..offset + 4].copy_from_slice(&steps.to_le_bytes());
            bytes[offset + 4..offset + 8].copy_from_slice(&prefix.to_le_bytes());
        }
        let stats = summarize(&bytes, (2, 2), 256);
        assert_eq!(stats.pixels, 4);
        assert_eq!(stats.steps, u64::from(u32::MAX) + 12);
        assert_eq!(stats.prefix, 5);
        assert_eq!((stats.quantile(50), stats.quantile(95)), (4, u32::MAX));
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
