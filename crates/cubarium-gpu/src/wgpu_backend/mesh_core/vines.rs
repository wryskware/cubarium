use super::*;
use crate::wgpu_backend::render_core::vine::{CopyDraw, Faces};
use std::sync::Arc;

pub(super) struct Vines {
    table: wgpu::Buffer,
    pub(super) rows: Vec<[i32; 4]>,
    held: HashMap<usize, (Faces, wgpu::Buffer)>,
    draws: Vec<(u32, u32, usize)>,
}
impl Vines {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            table: Self::table(gpu, 1),
            rows: Vec::new(),
            held: HashMap::new(),
            draws: Vec::new(),
        }
    }
    fn table(gpu: &Gpu, n: usize) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("vine brick copies"),
            size: n as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    pub(super) fn group(
        &self,
        gpu: &Gpu,
        pipes: &MeshPipelines,
        cam: &wgpu::Buffer,
        laps: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        group(
            gpu,
            "mesh glyph raster",
            &pipes.glyph_layout,
            &[
                (0, cam.as_entire_binding()),
                (
                    1,
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: laps,
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                ),
                (2, self.table.as_entire_binding()),
            ],
        )
    }
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) {
        for &(first, lap, key) in &self.draws {
            let (faces, buf) = &self.held[&key];
            pass.set_bind_group(3, group, &[(u64::from(lap) * LAP_STRIDE) as u32]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(first..first + 6, 0..faces.len() as u32);
        }
    }
}
impl MeshCore {
    pub(crate) fn set_vines(&mut self, gpu: &Gpu, mut copies: Vec<CopyDraw>) {
        let v = &mut self.vines;
        copies.sort_unstable_by_key(|c| c.origin);
        let mut held = HashMap::new();
        let mut rows = Vec::with_capacity(copies.len());
        v.draws.clear();
        for (i, c) in copies.into_iter().enumerate() {
            let flags = i32::from(c.layers[0].is_some()) | (i32::from(c.layers[1].is_some()) << 1);
            let [x, y, z] = c.origin;
            rows.push([x, y, z, flags | ((c.weight_b * 256.).round() as i32) << 2]);
            for (side, faces) in c.layers.into_iter().enumerate() {
                let Some(faces) = faces.filter(|f| !f.is_empty()) else {
                    continue;
                };
                let key = Arc::as_ptr(&faces) as usize;
                held.entry(key).or_insert_with(|| {
                    v.held.remove(&key).unwrap_or_else(|| {
                        let buf = gpu.buffer(&wgpu::BufferDescriptor {
                            label: Some("vine packed quads"),
                            size: faces.len() as u64 * 8,
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        gpu.queue
                            .write_buffer(&buf, 0, bytemuck::cast_slice(faces.as_slice()));
                        (faces, buf)
                    })
                });
                v.draws.push((
                    (12 * i + 6 * side) as u32,
                    lap_entry(self.pipes.wrap_z, c.lap.0, c.lap.1),
                    key,
                ));
            }
        }
        v.held = held;
        if rows != v.rows {
            if rows.len() as u64 * 16 > v.table.size() {
                v.table = Vines::table(gpu, rows.len().next_power_of_two());
                self.glyph_group = v.group(gpu, &self.pipes, &self.raster_cam, &self.lap_buffer);
            }
            if !rows.is_empty() {
                gpu.queue
                    .write_buffer(&v.table, 0, bytemuck::cast_slice(&rows));
            }
            v.rows = rows;
        }
    }
}
