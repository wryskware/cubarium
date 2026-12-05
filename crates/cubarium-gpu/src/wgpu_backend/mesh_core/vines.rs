use super::*;
use crate::wgpu_backend::render_core::vine::{CopyDraw, Faces, Ranges};
use std::sync::Arc;

#[derive(Default)]
struct Coverage {
    ranges: Option<Ranges>,
    cells: Option<Vec<[i32; 3]>>,
}

impl Coverage {
    fn cells(&mut self, faces: &Faces, ranges: &Option<Ranges>) -> &[[i32; 3]] {
        if self.ranges.as_ref().map(Arc::as_ptr) != ranges.as_ref().map(Arc::as_ptr) {
            self.ranges = ranges.clone();
            self.cells = None;
        }
        self.cells.get_or_insert_with(|| {
            let mut cells = std::collections::HashSet::new();
            let mut add = |quads: &[[u32; 2]]| {
                for &[position, pick] in quads {
                    let air = [0, 6, 12].map(|shift| ((position >> shift) & 63) as i32 / 8);
                    let source = std::array::from_fn(|a| {
                        let offset = ((pick >> (3 * a)) & 7) as i32;
                        air[a] + ((offset ^ 4) - 4)
                    });
                    cells.insert(air);
                    cells.insert(source);
                }
            };
            if let Some(ranges) = ranges {
                for range in ranges.iter() {
                    add(&faces[range.start as usize..range.end as usize]);
                }
            } else {
                add(faces);
            }
            cells.into_iter().collect()
        })
    }
}

/// VINE-VRAM: a fresh number for each set of vine allocations a mesh core holds, so a
/// presenter can tell that what it uploaded is gone (a new core, or the vines forgotten).
static EPOCHS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_epoch() -> u64 {
    EPOCHS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) struct Vines {
    /// Which set of allocations this is ([`MeshCore::vine_epoch`]).
    epoch: u64,
    table: wgpu::Buffer,
    pub(super) rows: Vec<[i32; 4]>,
    pub(super) copy_count: usize,
    held: HashMap<usize, (Faces, wgpu::Buffer, Coverage)>,
    allocation_left: usize,
    staging: HashMap<usize, (Faces, wgpu::Buffer, usize)>,
    requested: std::collections::HashSet<usize>,
    draws: Vec<(u32, u32, usize, std::ops::Range<u32>)>,
    /// PRESENTER-LEAN: the copies (in drawing order) the draws, rows and table were last built
    /// from, and the meshes those draws use: the same copies asked again keep them
    /// ([`MeshCore::set_vines`]).
    built: Vec<BuiltCopy>,
    built_keys: std::collections::HashSet<usize>,
    /// PRESENTER-LEAN: lists built afresh and lists kept as they were.
    pub(super) builds: (u64, u64),
    /// PIC-VINES: vine buffers made (packed meshes, tables), for the meter.
    buffers: u64,
}

/// PRESENTER-LEAN: what of a copy its draws and rows are made of: its place, its lap, its
/// meshes (held, so their addresses stay theirs), the faces it keeps, and the weight as drawn.
struct BuiltCopy {
    origin: [i32; 3],
    lap: (i32, i32),
    layers: [Option<Faces>; 2],
    ranges: Option<Ranges>,
    weight: i32,
}

impl BuiltCopy {
    fn of(c: &CopyDraw) -> Self {
        Self { origin: c.origin, lap: c.lap, layers: c.layers.clone(), ranges: c.ranges.clone(), weight: (c.weight_b * 256.).round() as i32 }
    }
    fn same(&self, c: &CopyDraw) -> bool {
        let arc = |a: &Option<Faces>, b: &Option<Faces>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.origin == c.origin
            && self.lap == c.lap
            && self.weight == (c.weight_b * 256.).round() as i32
            && arc(&self.layers[0], &c.layers[0])
            && arc(&self.layers[1], &c.layers[1])
            && match (&self.ranges, &c.ranges) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}
impl Vines {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            epoch: next_epoch(),
            table: Self::table(gpu, 1),
            rows: Vec::new(),
            copy_count: 0,
            held: HashMap::new(),
            allocation_left: 0,
            staging: HashMap::new(),
            requested: Default::default(),
            draws: Vec::new(),
            built: Vec::new(),
            built_keys: Default::default(),
            builds: (0, 0),
            buffers: 1,
        }
    }
    fn table(gpu: &Gpu, n: usize) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("vine copies and cell coverage"),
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
        Self::group_of(&self.table, gpu, pipes, cam, laps)
    }
    fn group_of(
        table: &wgpu::Buffer,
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
                (2, table.as_entire_binding()),
            ],
        )
    }
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) {
        for (first, lap, key, instances) in &self.draws {
            let (_, buf, _) = &self.held[key];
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

    /// PRESENTER-LEAN: vine draw lists built afresh, and kept as they were ([`Self::set_vines`]).
    pub(crate) fn vine_builds(&self) -> (u64, u64) {
        self.vines.builds
    }

    /// PIC-VINES: the draw calls the vine pass records, and the vine buffers made.
    pub(crate) fn vine_meter(&self) -> (u64, u64) {
        (self.vines.draws.len() as u64, self.vines.buffers)
    }

    /// VINE-VRAM: the set of vine allocations this core holds (changes when they are forgotten).
    pub(crate) fn vine_epoch(&self) -> u64 {
        self.vines.epoch
    }

    /// VINE-VRAM: **every packed vine mesh, staged or resident, forgotten**, with the draw list
    /// and coverage rows: what a fault in the vine's allocations or uploads may have left
    /// invalid is never drawn again. The copy table and its group stay (a table that could not
    /// be grown is never installed, [`Self::set_vines`]); with no rows nothing reads it, and
    /// the plain marks draw where fine detail was.
    pub(crate) fn forget_vines(&mut self) {
        let v = &mut self.vines;
        v.epoch = next_epoch();
        v.held.clear();
        v.staging.clear();
        v.requested.clear();
        v.draws.clear();
        v.rows.clear();
        v.built.clear();
        v.built_keys.clear();
        v.copy_count = 0;
        v.allocation_left = 0;
    }

    pub(crate) fn begin_vine_uploads(&mut self, cap: usize) {
        let used: usize = self.vines.held.values().map(|(f, _, _)| f.len() * 8)
            .chain(self.vines.staging.values().map(|(f, _, _)| f.len() * 8)).sum();
        self.vines.allocation_left = cap.saturating_sub(used);
    }

    pub(crate) fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        let v = &mut self.vines;
        let key = Arc::as_ptr(faces) as usize;
        if faces.is_empty() { return (true, 0); }
        if v.held.contains_key(&key) {
            v.requested.insert(key);
            return (true, 0);
        }
        let size = faces.len() * 8;
        if !v.staging.contains_key(&key) {
            if budget == 0 || size > v.allocation_left { return (false, 0); }
            v.allocation_left -= size;
        }
        v.requested.insert(key);
        let (_, buffer, offset) = v.staging.entry(key).or_insert_with(|| {
            v.buffers += 1;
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

    /// The copies drawn this frame and their coverage rows; the bytes written to the table.
    /// VINE-VRAM: a larger table is made in a fault scope of its own and installed only when
    /// it was made: a refused one hands its fault back (the caller forgets the vines) and the
    /// valid table and group stay bound.
    pub(crate) fn set_vines(&mut self, gpu: &Gpu, mut copies: Vec<CopyDraw>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        let v = &mut self.vines;
        copies.sort_unstable_by_key(|c| c.origin);
        // PRESENTER-LEAN: the copies the draws, rows and table were built from, again (a camera
        // that moved without changing which bricks show at which level): they stay as they
        // are. What a full build would do besides is kept: the meshes held are the ones drawn
        // (already moved out of staging when built) and those requested; the staged ones not
        // requested are dropped.
        if v.built.len() == copies.len() && v.built.iter().zip(&copies).all(|(b, c)| b.same(c)) {
            v.staging.retain(|key, _| v.requested.contains(key));
            v.held.retain(|key, _| v.built_keys.contains(key) || v.requested.contains(key));
            v.requested.clear();
            v.builds.1 += 1;
            return Ok(0);
        }
        v.builds.0 += 1;
        v.built = copies.iter().map(BuiltCopy::of).collect();
        v.built_keys.clear();
        let mut held = HashMap::new();
        // PRESENTER-LEAN: built every picture a fade or a new set of copies comes (most
        // pictures of a running world): FxHash, not SipHash; the rows are sorted below, so the
        // map's order never shows.
        let mut coverage: rustc_hash::FxHashMap<[i32; 3], i32> = Default::default();
        let mut rows = Vec::with_capacity(copies.len());
        v.copy_count = copies.len();
        v.draws.clear();
        for (i, c) in copies.into_iter().enumerate() {
            let weight = (c.weight_b * 256.).round() as i32;
            // Rank n belongs to side B when 16*n + 8 is below the weight.
            let rank_count = ((weight + 7) / 16).clamp(0, 16);
            let side_b = (1 << rank_count) - 1;
            let [x, y, z] = c.origin;
            rows.push([x, y, z, weight << 2]);
            for (side, faces) in c.layers.into_iter().enumerate() {
                let Some(faces) = faces.filter(|f| !f.is_empty()) else {
                    continue;
                };
                let key = Arc::as_ptr(&faces) as usize;
                let count = faces.len() as u32;
                v.built_keys.insert(key);
                let (faces, _, cells) = held.entry(key).or_insert_with(|| {
                    v.held.remove(&key).unwrap_or_else(|| {
                        if let Some((held, buf, uploaded)) = v.staging.remove(&key) {
                            debug_assert_eq!(uploaded, held.len() * 8);
                            return (held, buf, Coverage::default());
                        }
                        // Direct fixture callers can install an already prepared draw list.
                        v.buffers += 1;
                        let buf = gpu.buffer(&wgpu::BufferDescriptor {
                            label: Some("vine packed quads"),
                            size: faces.len() as u64 * 8,
                            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        gpu.queue
                            .write_buffer(&buf, 0, bytemuck::cast_slice(faces.as_slice()));
                        (faces, buf, Coverage::default())
                    })
                });
                let ranks = [side_b ^ 0xffff, side_b][side];
                if ranks != 0 {
                    for offset in cells.cells(faces, &c.ranges) {
                        let cell = std::array::from_fn(|a| c.origin[a] + offset[a]);
                        *coverage.entry(cell).or_insert(0) |= ranks;
                    }
                }
                let first = (12 * i + 6 * side) as u32;
                let lap = lap_entry(self.pipes.wrap_z, c.lap.0, c.lap.1);
                if let Some(ranges) = &c.ranges {
                    v.draws.extend(ranges.iter().cloned().map(|r| (first, lap, key, r)));
                } else {
                    v.draws.push((first, lap, key, 0..count));
                }
            }
        }
        let first_coverage = rows.len();
        rows.extend(coverage.into_iter().map(|([x, y, z], ranks)| [x, y, z, ranks]));
        rows[first_coverage..].sort_unstable();
        v.staging.retain(|key, _| v.requested.contains(key));
        // A complete side can be requested while its fade partner is still
        // staging. Keep it charged and reusable until that request is dropped.
        held.extend(v.held.drain().filter(|(key, _)| v.requested.contains(key)));
        v.requested.clear();
        v.held = held;
        let mut table_bytes = 0;
        if rows != v.rows {
            if rows.len() as u64 * 16 > v.table.size() {
                v.buffers += 1;
                let ((table, group), fault) = gpu.scoped(|| {
                    let table = Vines::table(gpu, rows.len().next_power_of_two());
                    let group = Vines::group_of(&table, gpu, &self.pipes, &self.raster_cam, &self.lap_buffer);
                    (table, group)
                });
                if let Some(fault) = fault {
                    return Err(fault);
                }
                v.table = table;
                self.glyph_group = group;
            }
            table_bytes = rows.len() * 16;
            if !rows.is_empty() {
                gpu.queue
                    .write_buffer(&v.table, 0, bytemuck::cast_slice(&rows));
            }
            v.rows = rows;
        }
        Ok(table_bytes)
    }
}
