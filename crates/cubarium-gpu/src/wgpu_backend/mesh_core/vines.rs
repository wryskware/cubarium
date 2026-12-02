use super::*;
use crate::wgpu_backend::render_core::vine::{CopyDraw, Faces};
use std::sync::Arc;

pub(super) struct Vines {
    table: wgpu::Buffer,
    pub(super) rows: Vec<[i32; 4]>,
    held: HashMap<usize, (Faces, wgpu::Buffer)>,
    allocation_left: usize,
    staging: HashMap<usize, (Faces, wgpu::Buffer, usize)>,
    requested: std::collections::HashSet<usize>,
    draws: Vec<(u32, u32, usize, std::ops::Range<u32>)>,
}
impl Vines {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            table: Self::table(gpu, 1),
            rows: Vec::new(),
            held: HashMap::new(),
            allocation_left: 0,
            staging: HashMap::new(),
            requested: Default::default(),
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
        for (first, lap, key, instances) in &self.draws {
            let (_, buf) = &self.held[key];
            pass.set_bind_group(3, group, &[(u64::from(*lap) * LAP_STRIDE) as u32]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(*first..first + 6, instances.clone());
        }
    }
}
impl MeshCore {
    /// Capture-only inventory of exposed cubes. Several sides of a cube count once.
    pub(crate) fn submitted_vine_cells(&self) -> [[u64; 8]; 3] {
        let mut counts = [[0; 8]; 3];
        for (_, _, key, instances) in &self.vines.draws {
            let mut last = None;
            for &[word, _] in self.vines.held[key].0[instances.start as usize..instances.end as usize].iter() {
                let pos = word & ((1 << 18) - 1);
                if last != Some(pos) {
                    counts[((word >> 21) & 3) as usize][((word >> 23) & 7) as usize] += 1;
                    last = Some(pos);
                }
            }
        }
        counts
    }

    pub(crate) fn begin_vine_uploads(&mut self, cap: usize) {
        let used: usize = self.vines.held.values().map(|(f, _)| f.len() * 8)
            .chain(self.vines.staging.values().map(|(f, _, _)| f.len() * 8)).sum();
        self.vines.allocation_left = cap.saturating_sub(used);
    }

    pub(crate) fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        let v = &mut self.vines;
        let key = Arc::as_ptr(faces) as usize;
        if faces.is_empty() || v.held.contains_key(&key) { return (true, 0); }
        v.requested.insert(key);
        let size = faces.len() * 8;
        if !v.staging.contains_key(&key) {
            if budget == 0 || size > v.allocation_left { return (false, 0); }
            v.allocation_left -= size;
        }
        let (_, buffer, offset) = v.staging.entry(key).or_insert_with(|| {
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("vine packed quads"), size: size as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (faces.clone(), buffer, 0)
        });
        let send = (size - *offset).min(budget);
        if send != 0 {
            let data = bytemuck::cast_slice(faces.as_slice());
            gpu.queue.write_buffer(buffer, *offset as u64, &data[*offset..*offset + send]);
            *offset += send;
        }
        (*offset == size, send)
    }

    pub(crate) fn set_vines(&mut self, gpu: &Gpu, mut copies: Vec<CopyDraw>) -> usize {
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
                let count = faces.len() as u32;
                held.entry(key).or_insert_with(|| {
                    v.held.remove(&key).unwrap_or_else(|| {
                        if let Some((held, buf, uploaded)) = v.staging.remove(&key) {
                            debug_assert_eq!(uploaded, held.len() * 8);
                            return (held, buf);
                        }
                        // Direct fixture callers can install an already prepared draw list.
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
                let first = (12 * i + 6 * side) as u32;
                let lap = lap_entry(self.pipes.wrap_z, c.lap.0, c.lap.1);
                if let Some(ranges) = &c.ranges {
                    v.draws.extend(ranges.iter().cloned().map(|r| (first, lap, key, r)));
                } else {
                    v.draws.push((first, lap, key, 0..count));
                }
            }
        }
        v.staging.retain(|key, _| v.requested.contains(key));
        v.requested.clear();
        v.held = held;
        let mut table_bytes = 0;
        if rows != v.rows {
            if rows.len() as u64 * 16 > v.table.size() {
                v.table = Vines::table(gpu, rows.len().next_power_of_two());
                self.glyph_group = v.group(gpu, &self.pipes, &self.raster_cam, &self.lap_buffer);
            }
            table_bytes = rows.len() * 16;
            if !rows.is_empty() {
                gpu.queue
                    .write_buffer(&v.table, 0, bytemuck::cast_slice(&rows));
            }
            v.rows = rows;
        }
        table_bytes
    }
}
