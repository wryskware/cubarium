//! The colony's plan cells are a separate instance stream. Replacing them never
//! invalidates a mesh, changes a pick, or touches the resident world volume.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{CoreView, Gpu, RenderCore, entry, group, layout, sampled, uniform};
use crate::wgpu_backend::mesh_core::laps_2d;

/// Input to the plan layer in canonical voxel coordinates.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PlanMarkCell {
    pub cell: [u32; 3],
    pub state: u32,
}

impl PlanMarkCell {
    pub const PENDING: u32 = 0;
    pub const BLOCKED: u32 = 1;
    pub const HIGHLIGHTED: u32 = 2;
}

/// Work on mark geometry only. Vertex counts are per visible world copy, uploads cumulative.
#[derive(Default, Clone, Copy, Debug)]
pub struct PlanMarkStats {
    pub vertices: u64,
    pub uploads: u64,
    pub bytes: u64,
    pub geometry_uploads: u64,
}

// One horizontal slice per tile. A row of occupancy or selection fits one word.
const SIDE: u32 = 32;
type Key = [u32; 3];
type Rows = [u32; SIDE as usize];

#[derive(Default, PartialEq, Eq)]
struct Tile {
    occupied: Rows,
    blocked: Rows,
    white: Rows,
}

fn key([x, y, z]: Key) -> Key { [x / SIDE, y, z / SIDE] }

#[derive(Default)]
pub struct PlanMarkTiles(BTreeMap<Key, Tile>);

impl FromIterator<PlanMarkCell> for PlanMarkTiles {
    fn from_iter<T: IntoIterator<Item = PlanMarkCell>>(cells: T) -> Self {
        let mut tiles = Self::default();
        for PlanMarkCell { cell, state } in cells {
            let tile = tiles.0.entry(key(cell)).or_default();
            let row = (cell[2] % SIDE) as usize;
            let bit = 1 << (cell[0] % SIDE);
            tile.occupied[row] |= bit;
            match state {
                PlanMarkCell::BLOCKED => tile.blocked[row] |= bit,
                PlanMarkCell::HIGHLIGHTED => tile.white[row] |= bit,
                _ => {}
            }
        }
        tiles
    }
}

impl PlanMarkTiles {
    pub fn state(&self, cell: Key) -> Option<u32> {
        let tile = self.0.get(&key(cell))?;
        let row = (cell[2] % SIDE) as usize;
        let bit = 1 << (cell[0] % SIDE);
        if tile.white[row] & bit != 0 { Some(PlanMarkCell::HIGHLIGHTED) }
        else if tile.blocked[row] & bit != 0 { Some(PlanMarkCell::BLOCKED) }
        else if tile.occupied[row] & bit != 0 { Some(PlanMarkCell::PENDING) }
        else { None }
    }

    fn occupied(&self, key: Key, row: usize) -> u32 {
        self.0.get(&key).map_or(0, |t| t.occupied[row])
    }

    fn changed(&self, other: &Self, keys: &mut BTreeSet<Key>) {
        for (k, v) in &self.0 {
            if other.0.get(k) != Some(v) { keys.insert(*k); }
        }
        keys.extend(other.0.keys().filter(|k| !self.0.contains_key(*k)).copied());
    }
}

fn neighbour(mut cell: Key, face: usize, dims: Key, wrap_z: bool) -> Option<Key> {
    let axis = face / 2;
    let n = i64::from(cell[axis]) + if face % 2 == 0 { -1 } else { 1 };
    let end = i64::from(dims[axis]);
    if end == 0 { return None; }
    cell[axis] = if axis == 0 || (axis == 2 && wrap_z) { n.rem_euclid(end) as u32 }
        else if (0..end).contains(&n) { n as u32 } else { return None };
    Some(cell)
}

#[derive(Default)]
pub(super) struct PlanMarkLayer {
    plan: Arc<PlanMarkTiles>,
    selection: Arc<PlanMarkTiles>,
    // Shells change when occupancy changes. Selecting an occupied cell only changes its mask.
    shells: BTreeSet<Key>,
    masks: BTreeSet<Key>,
    chunks: BTreeMap<Key, ChunkGpu>,
    gpu: Option<MarkGpu>,
    stats: PlanMarkStats,
}

impl RenderCore {
    pub fn plan_mark_stats(&self) -> PlanMarkStats { self.plan_marks.stats }

    pub fn set_plan_marks(&mut self, cells: Arc<[PlanMarkCell]>) {
        self.set_plan_tiles(Arc::new(cells.iter().copied().collect()), Arc::default());
    }

    pub fn set_plan_tiles(&mut self, plan: Arc<PlanMarkTiles>, selection: Arc<PlanMarkTiles>) {
        let layer = &mut self.plan_marks;
        let mut changed = BTreeSet::new();
        if !Arc::ptr_eq(&layer.plan, &plan) { layer.plan.changed(&plan, &mut changed); }
        if !Arc::ptr_eq(&layer.selection, &selection) { layer.selection.changed(&selection, &mut changed); }
        let (w, h, d) = self.world_size;
        let dims = [w.div_ceil(SIDE), h, d.div_ceil(SIDE)];
        for k in changed {
            layer.masks.insert(k);
            if plan.0.get(&k) != layer.plan.0.get(&k) { layer.shells.insert(k); }
            // Only shared boundaries whose occupancy changed can alter another tile's faces.
            let mut edges = [false; 6];
            let width = (w.saturating_sub(k[0] * SIDE)).clamp(1, SIDE);
            let depth = (d.saturating_sub(k[2] * SIDE)).clamp(1, SIDE);
            for row in 0..SIDE as usize {
                let old = layer.plan.occupied(k, row) | layer.selection.occupied(k, row);
                let new = plan.occupied(k, row) | selection.occupied(k, row);
                let delta = old ^ new;
                if delta == 0 { continue; }
                edges[0] |= delta & 1 != 0;
                edges[1] |= delta & (1 << (width - 1)) != 0;
                edges[2] = true;
                edges[3] = true;
                edges[4] |= row == 0;
                edges[5] |= row as u32 + 1 == depth;
            }
            if edges[2] {
                layer.shells.insert(k);
                layer.shells.extend((0..6).filter(|&face| edges[face])
                    .filter_map(|face| neighbour(k, face, dims, self.wrap_z))
                    .filter(|key| plan.0.contains_key(key) || selection.0.contains_key(key)));
            }
        }
        layer.plan = plan;
        layer.selection = selection;
    }
}

#[derive(Default, PartialEq)]
struct Faces {
    quads: Vec<u32>,
    // Quads after this point close the top only when the camera slices here.
    exposed: u32,
}

// Merge coplanar rectangles of one state. The shader repeats the stroke at each voxel edge.
fn rectangles(mut rows: Rows, face: usize, state: u32, out: &mut Vec<u32>) {
    for z in 0..SIDE as usize {
        while rows[z] != 0 {
            let x = rows[z].trailing_zeros();
            let width = if face / 2 == 0 { 1 } else { (rows[z] >> x).trailing_ones() };
            let mask = (u32::MAX >> (SIDE - width)) << x;
            let mut end = z + 1;
            if face / 2 != 2 {
                while end < rows.len() && rows[end] & mask == mask { end += 1; }
            }
            for row in &mut rows[z..end] { *row &= !mask; }
            out.push(x | ((z as u32) << 5) | ((width - 1) << 10) | (((end - z - 1) as u32) << 15)
                | ((face as u32) << 20) | (state << 23));
        }
    }
}

fn shell(k: Key, tile: &Tile, plan: &PlanMarkTiles, selection: &PlanMarkTiles, extra: bool, dims: Key, wrap_z: bool) -> Faces {
    let mut planes = [[[0u32; SIDE as usize]; 3]; 7];
    for (z, &row) in tile.occupied.iter().enumerate() {
        let mut bits = if extra { row & !plan.occupied(k, z) } else { row };
        while bits != 0 {
            let x = bits.trailing_zeros();
            let bit = 1 << x;
            bits &= !bit;
            let cell = [k[0] * SIDE + x, k[1], k[2] * SIDE + z as u32];
            let state = if extra || tile.white[z] & bit != 0 { PlanMarkCell::HIGHLIGHTED as usize }
                else { usize::from(tile.blocked[z] & bit != 0) };
            for face in 0..6 {
                let hidden = neighbour(cell, face, dims, wrap_z).is_some_and(|n| {
                    plan.state(n).is_some() || selection.state(n).is_some()
                });
                if !hidden { planes[face][state][z] |= bit; }
                else if face == 3 { planes[6][state][z] |= bit; }
            }
        }
    }
    let mut faces = Faces::default();
    for (plane, states) in planes.into_iter().enumerate() {
        if plane == 6 { faces.exposed = faces.quads.len() as u32; }
        for (state, rows) in states.into_iter().enumerate() {
            rectangles(rows, if plane == 6 { 3 } else { plane }, state as u32, &mut faces.quads);
        }
    }
    faces
}

#[derive(Default)]
struct Mesh {
    faces: Faces,
    buffer: Option<wgpu::Buffer>,
}

impl Mesh {
    fn update(&mut self, gpu: &Gpu, faces: Faces, stats: &mut PlanMarkStats) {
        if self.faces == faces { return; }
        let bytes = bytemuck::cast_slice(&faces.quads);
        if bytes.is_empty() { self.buffer = None; }
        else {
            if self.buffer.as_ref().is_none_or(|b| b.size() < bytes.len() as u64) {
                self.buffer = Some(buffer(gpu, "plan mark rectangles", bytes.len() as u64, wgpu::BufferUsages::VERTEX));
            }
            gpu.queue.write_buffer(self.buffer.as_ref().unwrap(), 0, bytes);
            stats.uploads += 1;
            stats.geometry_uploads += 1;
            stats.bytes += bytes.len() as u64;
        }
        self.faces = faces;
    }
}

#[derive(Default)]
struct ChunkGpu {
    plan: Mesh,
    extra: Mesh,
    mask: Rows,
    selection: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

impl ChunkGpu {
    fn select(&mut self, gpu: &Gpu, layout: &wgpu::BindGroupLayout, rows: Rows, stats: &mut PlanMarkStats) {
        if rows == self.mask { return; }
        if rows == [0; SIDE as usize] { self.selection = None; }
        else {
            let (buf, _) = self.selection.get_or_insert_with(|| mask_group(gpu, layout));
            let first = (0..rows.len()).find(|&i| rows[i] != self.mask[i]).unwrap();
            let last = (first..rows.len()).rfind(|&i| rows[i] != self.mask[i]).unwrap();
            let bytes = bytemuck::cast_slice(&rows[first..=last]);
            gpu.queue.write_buffer(buf, (first * 4) as u64, bytes);
            stats.uploads += 1;
            stats.bytes += bytes.len() as u64;
        }
        self.mask = rows;
    }
}

fn mask_group(gpu: &Gpu, layout: &wgpu::BindGroupLayout) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buf = buffer(gpu, "plan selection bits", u64::from(SIDE) * 4, wgpu::BufferUsages::UNIFORM);
    let bindings = group(gpu, "plan selection", layout, &[(0, buf.as_entire_binding())]);
    (buf, bindings)
}

struct MarkGpu {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    camera: wgpu::Buffer,
    mask_layout: wgpu::BindGroupLayout,
    empty_mask: wgpu::BindGroup,
    inputs: Option<(u64, wgpu::BindGroup)>,
}

fn buffer(gpu: &Gpu, label: &str, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label), size: bytes, usage: usage | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
    })
}

impl MarkGpu {
    fn new(gpu: &Gpu) -> Self {
        let shader = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plan mark boxes"), source: wgpu::ShaderSource::Wgsl(include_str!("../../../shaders/rcore_plan_marks.wgsl").into()),
        });
        let mask_layout = layout(gpu, "selection mask", &[entry(0, uniform(false), wgpu::ShaderStages::FRAGMENT)]);
        let (_, empty_mask) = mask_group(gpu, &mask_layout);
        let layout = layout(gpu, "plan mark inputs", &[
            entry(0, uniform(false), wgpu::ShaderStages::VERTEX_FRAGMENT),
            entry(1, sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), wgpu::ShaderStages::FRAGMENT),
        ]);
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("plan marks"), bind_group_layouts: &[Some(&layout), Some(&mask_layout)], immediate_size: 16,
        });
        let pipeline = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("plan marks"), layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader, entry_point: Some("vertex"), compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 4, step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Uint32],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader, entry_point: Some("fragment"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            multiview_mask: None, cache: gpu.disk_pipeline_cache(),
        });
        let camera = buffer(gpu, "plan mark camera", 7 * 16, wgpu::BufferUsages::UNIFORM);
        Self { pipeline, layout, camera, mask_layout, empty_mask, inputs: None }
    }
}

impl PlanMarkLayer {
    pub(super) fn release_target(&mut self) {
        if let Some(data) = &mut self.gpu { data.inputs = None; }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, view: &CoreView,
        (w, h, d): (u32, u32, u32), wrap_z: bool, generation: u64, surface: &wgpu::TextureView, target: &wgpu::TextureView,
        fill_opacity: f32, line_width: f32, glow: f32,
    ) {
        self.stats.vertices = 0;
        if self.plan.0.is_empty() && self.selection.0.is_empty() {
            self.chunks.clear();
            self.shells.clear();
            self.masks.clear();
            return;
        }
        let data = self.gpu.get_or_insert_with(|| MarkGpu::new(gpu));
        for k in std::mem::take(&mut self.shells) {
            let base = self.plan.0.get(&k);
            let selection = self.selection.0.get(&k);
            if base.is_none() && selection.is_none() { self.chunks.remove(&k); continue; }
            let chunk = self.chunks.entry(k).or_default();
            for (tile, mesh, extra) in [(base, &mut chunk.plan, false), (selection, &mut chunk.extra, true)] {
                let faces = tile.map_or_else(Faces::default, |t| shell(k, t, &self.plan, &self.selection, extra, [w,h,d], wrap_z));
                mesh.update(gpu, faces, &mut self.stats);
            }
        }
        for k in std::mem::take(&mut self.masks) {
            if let Some(chunk) = self.chunks.get_mut(&k) {
                let rows = std::array::from_fn(|i| self.plan.occupied(k, i) & self.selection.occupied(k, i));
                chunk.select(gpu, &data.mask_layout, rows, &mut self.stats);
            }
        }
        let [a, b, c, e] = view.view_proj;
        let [ex, ey, ez] = view.eye;
        let [fx, fy, fz] = view.forward;
        let frame = [a, b, c, e, [ex, ey, ez, 0.], [fx, fy, fz, view.visible_top(h) as f32], [fill_opacity, line_width, glow, 0.]];
        gpu.queue.write_buffer(&data.camera, 0, bytemuck::cast_slice(&frame));
        if data.inputs.as_ref().is_none_or(|(g, _)| *g != generation) {
            data.inputs = Some((generation, group(gpu, "plan marks", &data.layout, &[
                (0, data.camera.as_entire_binding()), (1, wgpu::BindingResource::TextureView(surface)),
            ])));
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("plan mark boxes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })], ..Default::default()
        });
        pass.set_pipeline(&data.pipeline);
        pass.set_bind_group(0, &data.inputs.as_ref().unwrap().1, &[]);
        let dims = [w as f32, h as f32, d as f32];
        let top = view.visible_top(h) as u32;
        for (lap, (x, z)) in laps_2d(view, dims, wrap_z, 0.).in_view(view, dims, 0.).into_iter().enumerate() {
            for (&[tx, y, tz], chunk) in &self.chunks {
                if y >= top { continue; }
                let origin = [(tx * SIDE) as f32 + x as f32 * dims[0], y as f32, (tz * SIDE) as f32 + z as f32 * dims[2], 0.];
                pass.set_immediates(0, bytemuck::cast_slice(&origin));
                pass.set_bind_group(1, chunk.selection.as_ref().map_or(&data.empty_mask, |(_, g)| g), &[]);
                for mesh in [&chunk.plan, &chunk.extra] {
                    let Some(buffer) = &mesh.buffer else { continue };
                    let count = if y + 1 == top { mesh.faces.quads.len() as u32 } else { mesh.faces.exposed };
                    if count == 0 { continue; }
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, 0..count);
                    if lap == 0 { self.stats.vertices += u64::from(count) * 6; }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_shell_culls_wrapped_seams_and_opens_slice_caps() {
        // A partial last tile on both horizontal axes, with unlike states across each seam.
        let dims = [SIDE + 1, 3, SIDE + 1];
        let base = [0, 1, 0];
        let plan: PlanMarkTiles = [base, [SIDE, 1, 0], [0, 1, SIDE], [0, 2, 0]].into_iter()
            .map(|cell| PlanMarkCell { cell, state: u32::from(cell != base) }).collect();
        let key = key(base);
        for wrap_z in [false, true] {
            let mesh = shell(key, &plan.0[&key], &plan, &Default::default(), false, dims, wrap_z);
            let face_ids = |quads: &[u32]| quads.iter().map(|q| (q >> 20) & 7).collect::<Vec<_>>();
            let exposed = face_ids(&mesh.quads[..mesh.exposed as usize]);
            assert!(!exposed.contains(&0), "x seam");
            assert_eq!(exposed.contains(&4), !wrap_z, "z boundary");
            assert!(!exposed.contains(&3), "covered top");
            assert_eq!(face_ids(&mesh.quads[mesh.exposed as usize..]), [3], "slice cap");
        }
    }
}
