//! PIC-VINES: the fine latticevine's GPU state, kept from picture to picture and changed only
//! where a copy changed. Every packed mesh lives in one vertex slab ([`Slab`]); every visible
//! copy holds a stable row of the copy table (its place and fade weight) and its own draw
//! arguments, drawn a lap at a time by one indirect multi-draw; the cells its meshes cover are
//! rows of a hash in the same table ([`Table`]), which the stamped cells' fragment reads to
//! step aside where fine detail is drawn (`mesh_raster.wgsl`'s `vineReplaces`). A fade moves
//! one copy row; a copy that comes, goes or changes mesh moves its own rows and arguments;
//! nothing is rebuilt for the whole view, and no buffer is made while the slab, the table and
//! the argument buffer have room.
use super::*;
use crate::wgpu_backend::render_core::vine::{CopyChange, CopyDraw, Faces, Ranges, side_bounds, side_runs};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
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
            let mut cells = FxHashSet::default();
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

/// PIC-VINES: a coverage row never written (a probe stops there) and one removed (a probe
/// passes it).
const EMPTY: i32 = -1;
const GONE: i32 = -2;
/// The fewest coverage rows a hash holds, and the fewest packed faces a slab holds.
const MIN_HASH: u32 = 1024;
const MIN_SLAB: u32 = 1 << 16;
/// PIC-VINES: the scatter: patch k (from 1) is a head `[index, 0 table | 1 arguments, 0, 0]`
/// and a value; `patches[0].x` counts them.
pub(crate) const PATCH_SHADER: &str = "
@group(0) @binding(0) var<storage, read> patches: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> table: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read_write> args: array<vec4<u32>>;
@compute @workgroup_size(64)
fn vinePatch(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < patches[0].x) {
        let head = patches[1u + 2u * id.x];
        let value = patches[2u + 2u * id.x];
        if (head.y == 0u) { table[head.x] = value; } else { args[head.x] = value; }
    }
}
";

/// PIC-VINES: the scatter's pipeline, its patch buffer (`cap` patches) and its group (made
/// again when the table, the arguments or the patch buffer are).
struct Patcher {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    buffer: wgpu::Buffer,
    cap: usize,
    group: Option<wgpu::BindGroup>,
}

impl Patcher {
    fn new(gpu: &Gpu) -> Self {
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let cs = wgpu::ShaderStages::COMPUTE;
        let layout = super::layout(gpu, "vine patches", &[entry(0, storage(true), cs), entry(1, storage(false), cs), entry(2, storage(false), cs)]);
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vine patches"),
            source: wgpu::ShaderSource::Wgsl(PATCH_SHADER.into()),
        });
        let pipeline_layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vine patches"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some("vine patches"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("vinePatch"),
            compilation_options: Default::default(),
            cache: gpu.disk_pipeline_cache(),
        });
        Self { layout, pipeline, buffer: Self::buffer(gpu, 0), cap: 0, group: None }
    }
    fn buffer(gpu: &Gpu, patches: usize) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("vine patches"),
            size: (1 + 2 * patches as u64) * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
}

/// PIC-VINES: the coverage hash's first row for an unwrapped cell in a hash of `1 << bits`
/// rows (`mesh_raster.wgsl`'s `vineSlot`, the same arithmetic in wrapping 32-bit integers).
pub(crate) fn cell_slot(c: [i32; 3], bits: u32) -> u32 {
    let h = (c[0] as u32).wrapping_mul(73_856_093) ^ (c[1] as u32).wrapping_mul(19_349_663) ^ (c[2] as u32).wrapping_mul(83_492_791);
    h.wrapping_mul(0x9E37_79B1) >> (32 - bits)
}

/// The dither ranks a contributor's sides (bit 0 side A, bit 1 side B) hold at fade weight
/// `weight` (1/256): rank n belongs to side B when 16 n + 8 is below the weight
/// (`mesh_raster.wgsl`'s `vineRanks`; the shader alone reads the ranks, so this is for tests).
#[cfg(test)]
pub(crate) fn side_ranks(weight: i32, sides: u32) -> u32 {
    let rank_count = ((weight + 7) / 16).clamp(0, 16) as u32;
    let side_b = (1u32 << rank_count) - 1;
    (if sides & 1 != 0 { side_b ^ 0xffff } else { 0 }) | (if sides & 2 != 0 { side_b } else { 0 })
}

/// PIC-VINES: **the copy table**, as the GPU holds it: `copy_cap` copy rows (`[x, y, z,
/// weight << 2]`, a copy's place and fade weight, read by `vsVine` and by coverage), then a
/// hash of `hash_cap` coverage rows (`[x, y, z, slot << 2 | sides]`: an unwrapped cell that
/// one side or both of a copy's meshes cover; several rows may name one cell). Removed rows
/// stay as `GONE`; the hash is made again only when its rows are half used.
#[derive(Default)]
pub(crate) struct Table {
    pub(crate) rows: Vec<[i32; 4]>,
    copy_cap: u32,
    hash_cap: u32,
    /// Hash rows in use or `GONE`, and in use.
    used: u32,
    live: u32,
    free_slots: Vec<u32>,
    slot_hw: u32,
    dirty: Vec<u32>,
    whole: bool,
}

impl Table {
    fn hash_bits(&self) -> u32 {
        self.hash_cap.trailing_zeros()
    }
    /// The coverage rows' first and end in the table (equal when there are none).
    pub(crate) fn hash_range(&self) -> (u32, u32) {
        (self.copy_cap, self.copy_cap + self.hash_cap)
    }
    fn take_slot(&mut self) -> u32 {
        if let Some(s) = self.free_slots.pop() {
            return s;
        }
        if self.slot_hw == self.copy_cap {
            // The copy rows grow: the hash rows move up behind them, all written again.
            let cap = (self.copy_cap * 2).max(256);
            let hash = self.rows.split_off(self.copy_cap as usize);
            self.rows.resize(cap as usize, [0; 4]);
            self.rows.extend(hash);
            self.copy_cap = cap;
            self.whole = true;
        }
        self.slot_hw += 1;
        self.slot_hw - 1
    }
    fn set_copy(&mut self, slot: u32, row: [i32; 4]) {
        self.rows[slot as usize] = row;
        self.dirty.push(slot);
    }
    /// A hash row for `cell` holding `value`; its index in the hash. The caller makes room
    /// first ([`Self::room`]).
    fn insert(&mut self, cell: [i32; 3], value: i32) -> u32 {
        debug_assert!((self.used + 1) * 2 <= self.hash_cap);
        let mask = self.hash_cap - 1;
        let mut at = cell_slot(cell, self.hash_bits());
        loop {
            let row = &mut self.rows[(self.copy_cap + at) as usize];
            if row[3] < 0 {
                if row[3] == EMPTY {
                    self.used += 1;
                }
                *row = [cell[0], cell[1], cell[2], value];
                self.live += 1;
                self.dirty.push(self.copy_cap + at);
                return at;
            }
            at = (at + 1) & mask;
        }
    }
    fn remove(&mut self, at: u32) {
        let i = self.copy_cap + at;
        self.rows[i as usize][3] = GONE;
        self.live -= 1;
        self.dirty.push(i);
    }
    /// Whether `more` rows fit without the hash passing half used.
    fn room(&self, more: u32) -> bool {
        (self.used + more) * 2 <= self.hash_cap
    }
    /// The hash made again for its live rows and `more`, a quarter full or less: every live
    /// row's slot and new index (for the copies' row lists).
    fn rehash(&mut self, more: u32) -> Vec<(u32, u32)> {
        let old: Vec<[i32; 4]> = self.rows.split_off(self.copy_cap as usize);
        let cap = ((self.live + more) * 4).next_power_of_two().max(MIN_HASH);
        self.rows.resize((self.copy_cap + cap) as usize, [0, 0, 0, EMPTY]);
        self.hash_cap = cap;
        self.used = 0;
        self.live = 0;
        self.whole = true;
        let mut moved = Vec::new();
        for row in old {
            if row[3] >= 0 {
                let at = self.insert([row[0], row[1], row[2]], row[3]);
                moved.push(((row[3] >> 2) as u32, at));
            }
        }
        moved
    }
    /// The ranks a fragment in `cell` reads (the shader's `vineReplaces` before its pixel
    /// test), for tests.
    #[cfg(test)]
    pub(crate) fn ranks_at(&self, cell: [i32; 3]) -> u32 {
        if self.hash_cap == 0 {
            return 0;
        }
        let mask = self.hash_cap - 1;
        let mut at = cell_slot(cell, self.hash_bits());
        let mut ranks = 0;
        for _ in 0..=mask {
            let row = self.rows[(self.copy_cap + at) as usize];
            if row[3] == EMPTY {
                break;
            }
            if row[3] >= 0 && row[..3] == cell {
                let copy = self.rows[(row[3] >> 2) as usize];
                ranks |= side_ranks(copy[3] >> 2, (row[3] & 3) as u32);
            }
            at = (at + 1) & mask;
        }
        ranks
    }
    /// Empty, no rows at all (a copy-row capacity kept here could be one the GPU table never
    /// got, its growth refused: every later set would ask for it again).
    fn reset(&mut self) {
        self.rows.clear();
        self.copy_cap = 0;
        self.hash_cap = 0;
        self.used = 0;
        self.live = 0;
        self.free_slots.clear();
        self.slot_hw = 0;
        self.dirty.clear();
        self.whole = false;
    }
}

/// PIC-VINES: **packed faces in one vertex buffer**, first fit over the free runs (merged on
/// release). Places and lengths in faces (8 bytes).
#[derive(Default)]
pub(crate) struct Slab {
    buffer: Option<wgpu::Buffer>,
    pub(crate) cap: u32,
    free: BTreeMap<u32, u32>,
    pub(crate) used: u32,
}

impl Slab {
    /// A free run of `n` faces taken, its first face; `None` when no run is long enough.
    pub(crate) fn take(&mut self, n: u32) -> Option<u32> {
        let (&start, &len) = self.free.iter().find(|(_, len)| **len >= n)?;
        self.free.remove(&start);
        if len > n {
            self.free.insert(start + n, len - n);
        }
        self.used += n;
        Some(start)
    }
    /// The run `start .. start + n` free again, merged with the free runs beside it.
    pub(crate) fn give(&mut self, start: u32, n: u32) {
        if n == 0 {
            return;
        }
        self.used -= n;
        let (mut s, mut l) = (start, n);
        if let Some((&ps, &pl)) = self.free.range(..start).next_back()
            && ps + pl == start
        {
            self.free.remove(&ps);
            s = ps;
            l += pl;
        }
        if let Some(nl) = self.free.remove(&(start + n)) {
            l += nl;
        }
        self.free.insert(s, l);
    }
    /// An empty slab of `cap` faces with no buffer (for tests).
    #[cfg(test)]
    pub(crate) fn empty(cap: u32) -> Self {
        Self { cap, free: BTreeMap::from([(0, cap)]), ..Default::default() }
    }
}

/// A packed mesh in the slab: its first face, the bytes written so far, the cells it covers
/// and the copy layers drawing it.
struct Mesh {
    faces: Faces,
    /// VINE-PREP: where each side's quads start ([`side_bounds`]), when grouped by side.
    sides: Option<[u32; 7]>,
    at: u32,
    sent: usize,
    cells: Coverage,
    uses: u32,
    /// VINE-PICK: released by the caller ([`MeshCore::change_vines`]): it leaves the slab
    /// when the last copy drawing it goes.
    doomed: bool,
}

/// Charge a new mesh in full on its first write, even for a partial upload. A
/// mesh already in the slab can finish even if the cap has since gone down.
fn request_upload(
    faces: &Faces, budget: usize, sent: Option<usize>,
    allocation_left: &mut usize, requested: &mut FxHashSet<usize>,
) -> (bool, usize) {
    if faces.is_empty() {
        return (true, 0);
    }
    let size = faces.len() * 8;
    if sent.is_none() {
        if budget == 0 || size > *allocation_left {
            return (false, 0);
        }
        *allocation_left -= size;
    }
    requested.insert(Arc::as_ptr(faces) as usize);
    let remaining = size - sent.unwrap_or(0);
    (remaining <= budget, remaining.min(budget))
}

/// The helper borrows the core's CPU mesh table by moving it here for one
/// selection. Only this picture's writes need extra records, bounded by the
/// presenter's write budget. The slab and all device objects stay on the core.
#[must_use = "apply the uploads on the same core or forget its vine allocations"]
pub struct VineUploadPlan {
    epoch: u64,
    meshes: FxHashMap<usize, Mesh>,
    requested: FxHashSet<usize>,
    allocation_left: usize,
    progress: FxHashMap<usize, usize>,
    writes: Vec<(Faces, usize)>,
}

impl VineUploadPlan {
    /// The same answer as an immediate upload, including earlier requests for
    /// this mesh in this picture. Keep separate writes in their original order.
    pub fn upload(&mut self, faces: &Faces, budget: usize) -> (bool, usize) {
        let key = Arc::as_ptr(faces) as usize;
        let sent = self.progress.get(&key).copied().or_else(|| self.meshes.get(&key).map(|m| m.sent));
        let (done, send) = request_upload(faces, budget, sent, &mut self.allocation_left, &mut self.requested);
        if send != 0 {
            self.progress.insert(key, sent.unwrap_or(0) + send);
            self.writes.push((faces.clone(), send));
        }
        (done, send)
    }
}

/// One draw of a copy: its argument (in its lap's region), side, mesh and faces.
struct Draw {
    arg: u32,
    side: u32,
    key: usize,
    range: std::ops::Range<u32>,
}

/// A copy set on the core: its table row, its lap (its region of arguments), what it was set
/// from, its draws and coverage rows, and the set that last named it.
struct Placed {
    slot: u32,
    lap: u32,
    built: BuiltCopy,
    draws: Vec<Draw>,
    rows: Vec<u32>,
    stamp: u64,
}

/// PIC-VINES: the draws' indirect arguments (`[vertex_count, instance_count, first_vertex,
/// first_instance]`), a region of the buffer for each lap (each drawn with its lap bound). A
/// freed argument draws no instance until it is reused.
#[derive(Default)]
struct Region {
    base: u32,
    cap: u32,
    hw: u32,
    live: u32,
    free: Vec<u32>,
}

#[derive(Default)]
struct Args {
    regions: BTreeMap<u32, Region>,
    cpu: Vec<[u32; 4]>,
    dirty: Vec<u32>,
    whole: bool,
}

impl Args {
    /// An argument of lap `lap`'s region, its index there.
    fn take(&mut self, lap: u32) -> u32 {
        let r = self.regions.entry(lap).or_default();
        r.live += 1;
        if let Some(i) = r.free.pop() {
            return i;
        }
        if r.hw == r.cap {
            self.grow(lap);
        }
        let r = self.regions.get_mut(&lap).unwrap();
        r.hw += 1;
        r.hw - 1
    }
    /// Lap `lap`'s region doubled; every region laid out again in lap order (indices within a
    /// region stay).
    fn grow(&mut self, lap: u32) {
        let mut cpu = Vec::with_capacity(self.cpu.len() * 2 + 64);
        for (l, r) in &mut self.regions {
            let cap = if *l == lap { (r.cap * 2).max(64) } else { r.cap };
            let base = cpu.len();
            cpu.extend_from_slice(&self.cpu[r.base as usize..(r.base + r.hw) as usize]);
            cpu.resize(base + cap as usize, [0; 4]);
            r.base = base as u32;
            r.cap = cap;
        }
        self.cpu = cpu;
        self.whole = true;
    }
    fn set(&mut self, lap: u32, i: u32, arg: [u32; 4]) {
        let at = self.regions[&lap].base + i;
        self.cpu[at as usize] = arg;
        self.dirty.push(at);
    }
    fn give(&mut self, lap: u32, i: u32) {
        self.set(lap, i, [0; 4]);
        let r = self.regions.get_mut(&lap).unwrap();
        r.live -= 1;
        r.free.push(i);
    }
}

pub(super) struct Vines {
    /// Which set of allocations this is ([`MeshCore::vine_epoch`]).
    epoch: u64,
    /// Whether the device takes a first instance from indirect arguments (else the same
    /// arguments are drawn directly).
    indirect: bool,
    table_buffer: wgpu::Buffer,
    table: Table,
    args_buffer: wgpu::Buffer,
    args: Args,
    slab: Slab,
    meshes: FxHashMap<usize, Mesh>,
    /// Bytes of every mesh in the slab; what is left of the frame's cap; the cap.
    mesh_bytes: usize,
    allocation_left: usize,
    cap: usize,
    requested: FxHashSet<usize>,
    copies: FxHashMap<[i32; 3], Placed>,
    by_slot: Vec<[i32; 3]>,
    stamp: u64,
    /// PRESENTER-LEAN: sets that changed something, and sets that changed nothing.
    pub(super) builds: (u64, u64),
    /// PIC-VINES: vine buffers made (slab, table, arguments), for the meter.
    buffers: u64,
    /// PIC-VINES: the last set's work, for the meter.
    pub(super) last: SetCounts,
    patcher: Option<Patcher>,
    /// PIC-VINES: the scatters recorded (`serial`), the last one known submitted, and the
    /// entries of each recorded since (table rows, arguments).
    serial: u64,
    confirmed: Arc<std::sync::atomic::AtomicU64>,
    unconfirmed: std::collections::VecDeque<(u64, Vec<u32>, Vec<u32>)>,
}

/// PIC-VINES: what the last [`MeshCore::set_vines`] did: copies set anew (new or changed),
/// fade weights rewritten, copies taken away, and the buffer writes it made.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetCounts {
    pub installed: u32,
    pub weights: u32,
    /// VINE-PREP: copies whose drawn sides alone changed (their arguments set again).
    pub sides: u32,
    pub removed: u32,
    pub writes: u32,
    pub bytes: usize,
    /// Entries the picture's scatter set (recorded after the set).
    pub patches: u32,
    /// Microseconds: the copies compared and set, those not named taken away with the meshes
    /// no one draws, and the writes.
    pub us: [u32; 3],
}

/// PRESENTER-LEAN: what of a copy its draws and rows are made of: its place, its lap, its
/// meshes (held, so their addresses stay theirs), the faces it keeps, and the weight as drawn.
struct BuiltCopy {
    origin: [i32; 3],
    lap: (i32, i32),
    layers: [Option<Faces>; 2],
    ranges: Option<Ranges>,
    weight: i32,
    /// VINE-PREP: the sides drawn (the draws only: coverage is every side's).
    sides: u8,
}

impl BuiltCopy {
    fn of(c: &CopyDraw) -> Self {
        Self { origin: c.origin, lap: c.lap, layers: c.layers.clone(), ranges: c.ranges.clone(), weight: weight_of(c), sides: c.sides }
    }
    /// The same coverage, and the same draws but for the sides (the weight aside).
    fn same_shape(&self, c: &CopyDraw) -> bool {
        let arc = |a: &Option<Faces>, b: &Option<Faces>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.origin == c.origin
            && self.lap == c.lap
            && arc(&self.layers[0], &c.layers[0])
            && arc(&self.layers[1], &c.layers[1])
            && match (&self.ranges, &c.ranges) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

fn weight_of(c: &CopyDraw) -> i32 {
    (c.weight_b * 256.).round() as i32
}

impl Vines {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            epoch: next_epoch(),
            indirect: gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE),
            table_buffer: Self::table(gpu, 1),
            table: Table::default(),
            args_buffer: Self::args_buffer(gpu, 1),
            args: Args::default(),
            slab: Slab::default(),
            meshes: FxHashMap::default(),
            mesh_bytes: 0,
            allocation_left: 0,
            cap: 0,
            requested: FxHashSet::default(),
            copies: FxHashMap::default(),
            by_slot: Vec::new(),
            stamp: 0,
            builds: (0, 0),
            buffers: 2,
            last: SetCounts::default(),
            patcher: None,
            serial: 0,
            confirmed: Arc::default(),
            unconfirmed: Default::default(),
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
    fn args_buffer(gpu: &Gpu, n: usize) -> wgpu::Buffer {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("vine draws"),
            size: n as u64 * 16,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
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
        Self::group_of(&self.table_buffer, gpu, pipes, cam, laps)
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
    /// The coverage rows' first and end in the table (`rc.opts.y`, `.z`).
    pub(super) fn coverage_rows(&self) -> (u32, u32) {
        self.table.hash_range()
    }
    /// Whether any vine draw is set.
    pub(super) fn drawn(&self) -> bool {
        self.slab.buffer.is_some() && self.args.regions.values().any(|r| r.live > 0)
    }
    /// The draw calls [`Self::draw`] records: one multi-draw a lap with draws, or (without
    /// first-instance indirect draws) one draw an argument.
    fn calls(&self) -> u64 {
        if self.indirect {
            self.args.regions.values().filter(|r| r.live > 0).count() as u64
        } else {
            self.args.regions.values().map(|r| u64::from(r.live)).sum()
        }
    }
    /// PIC-VINES: every vine copy's draws, a lap at a time: the slab bound once, the lap's
    /// group, and its region of arguments in one indirect multi-draw (or, on a device that
    /// takes no first instance from indirect arguments, the same arguments drawn directly).
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, group: &wgpu::BindGroup) {
        let Some(slab) = &self.slab.buffer else { return };
        pass.set_vertex_buffer(0, slab.slice(..));
        for (lap, r) in &self.args.regions {
            if r.live == 0 {
                continue;
            }
            pass.set_bind_group(3, group, &[(u64::from(*lap) * LAP_STRIDE) as u32]);
            if self.indirect {
                pass.multi_draw_indirect(&self.args_buffer, u64::from(r.base) * 16, r.hw);
            } else {
                for a in &self.args.cpu[r.base as usize..(r.base + r.hw) as usize] {
                    if a[1] != 0 {
                        pass.draw(a[2]..a[2] + a[0], a[3]..a[3] + a[1]);
                    }
                }
            }
        }
    }

    /// PIC-VINES: room in the patch buffer for every entry the next scatter may carry (those
    /// changed since the last scatter and those of scatters not known submitted); the pipeline
    /// made on first use. Called by the set, so a refused buffer is the vine's fault, handed back
    /// from a scope of its own (the caller forgets the vines, [`MeshCore::forget_vines`]).
    fn patch_room(&mut self, gpu: &Gpu) -> Result<(), crate::wgpu_backend::memory::GpuFault> {
        let n = self.table.dirty.len() + self.args.dirty.len()
            + self.unconfirmed.iter().map(|u| u.1.len() + u.2.len()).sum::<usize>();
        if n == 0 || self.patcher.as_ref().is_some_and(|p| n <= p.cap) {
            return Ok(());
        }
        let cap = n.next_power_of_two();
        let made = self.patcher.is_none();
        let (buffer, fault) = gpu.scoped(|| {
            if made {
                self.patcher = Some(Patcher::new(gpu));
            }
            Patcher::buffer(gpu, cap)
        });
        self.buffers += 1;
        if let Some(fault) = fault {
            return Err(fault);
        }
        let p = self.patcher.as_mut().unwrap();
        (p.buffer, p.cap, p.group) = (buffer, cap, None);
        Ok(())
    }

    /// PIC-VINES: a table or argument buffer made again (or laid out again) is written whole
    /// now; what then waits for a scatter is moot. The bytes written; the writes counted.
    fn write_whole(&mut self, gpu: &Gpu, writes: &mut u32) -> usize {
        let mut bytes = 0;
        if std::mem::take(&mut self.table.whole) {
            let rows: &[[u32; 4]] = bytemuck::cast_slice(&self.table.rows);
            if !rows.is_empty() {
                gpu.queue.write_buffer(&self.table_buffer, 0, bytemuck::cast_slice(rows));
                *writes += 1;
            }
            bytes += rows.len() * 16;
            self.table.dirty.clear();
            self.unconfirmed.iter_mut().for_each(|u| u.1.clear());
        }
        if std::mem::take(&mut self.args.whole) {
            if !self.args.cpu.is_empty() {
                gpu.queue.write_buffer(&self.args_buffer, 0, bytemuck::cast_slice(&self.args.cpu));
                *writes += 1;
            }
            bytes += self.args.cpu.len() * 16;
            self.args.dirty.clear();
            self.unconfirmed.iter_mut().for_each(|u| u.2.clear());
        }
        bytes
    }

    /// PIC-VINES: **the rows and arguments changed, scattered into place at the start of the
    /// picture's own commands**: one queue write of the patch list (each changed entry with
    /// its value now) and one compute dispatch, before the raster reads them. The entries a
    /// scatter not yet known to be submitted carried go again (a picture dropped unsubmitted
    /// loses nothing; one still in flight has them set twice, to the same values): a recorded
    /// scatter counts as submitted once its work is done (`on_submitted_work_done`, which only
    /// a submitted command buffer reports), and the scatter after it carried everything it
    /// did. The patches recorded.
    ///
    /// The order on the queue: the patch list's write lands at the start of the submission
    /// that carries it (a queue's writes go at the start of the next submission, whichever
    /// thread makes it), so before this picture's commands; a picture submitted earlier read
    /// the list and the table before it in queue order (wgpu orders a buffer's uses across
    /// submissions on one queue).
    pub(super) fn record_patches(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) -> usize {
        let confirmed = self.confirmed.load(std::sync::atomic::Ordering::Acquire);
        self.unconfirmed.retain(|u| u.0 > confirmed);
        let t = &mut self.table;
        let a = &mut self.args;
        if t.dirty.is_empty() && a.dirty.is_empty() && self.unconfirmed.iter().all(|u| u.1.is_empty() && u.2.is_empty()) {
            return 0;
        }
        for d in [&mut t.dirty, &mut a.dirty] {
            d.sort_unstable();
            d.dedup();
        }
        let mut rows_at: Vec<u32> = t.dirty.iter().chain(self.unconfirmed.iter().flat_map(|u| &u.1)).copied().collect();
        let mut args_at: Vec<u32> = a.dirty.iter().chain(self.unconfirmed.iter().flat_map(|u| &u.2)).copied().collect();
        for d in [&mut rows_at, &mut args_at] {
            d.sort_unstable();
            d.dedup();
        }
        let rows: &[[u32; 4]] = bytemuck::cast_slice(&t.rows);
        let mut patches: Vec<[u32; 4]> = Vec::with_capacity(1 + 2 * (rows_at.len() + args_at.len()));
        patches.push([(rows_at.len() + args_at.len()) as u32, 0, 0, 0]);
        patches.extend(rows_at.iter().flat_map(|&i| [[i, 0, 0, 0], rows[i as usize]]));
        patches.extend(args_at.iter().flat_map(|&i| [[i, 1, 0, 0], a.cpu[i as usize]]));
        let n = rows_at.len() + args_at.len();
        // The patch buffer is made by the set, in the vine's own fault scope ([`Self::patch_room`]).
        let Some(p) = self.patcher.as_mut().filter(|p| n <= p.cap) else { return 0 };
        let group = p.group.get_or_insert_with(|| group(gpu, "vine patches", &p.layout, &[
            (0, p.buffer.as_entire_binding()),
            (1, self.table_buffer.as_entire_binding()),
            (2, self.args_buffer.as_entire_binding()),
        ]));
        gpu.queue.write_buffer(&p.buffer, 0, bytemuck::cast_slice(&patches));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("vine patches"), timestamp_writes: None });
            pass.set_pipeline(&p.pipeline);
            pass.set_bind_group(0, &*group, &[]);
            pass.dispatch_workgroups((n as u32).div_ceil(64), 1, 1);
        }
        self.serial += 1;
        let (serial, done) = (self.serial, self.confirmed.clone());
        encoder.on_submitted_work_done(move || {
            done.fetch_max(serial, std::sync::atomic::Ordering::Release);
        });
        self.unconfirmed.push_back((serial, std::mem::take(&mut t.dirty), std::mem::take(&mut a.dirty)));
        self.last.patches = n as u32;
        n
    }

    /// A run of `n` faces in the slab; the slab made, grown or packed when no free run is
    /// long enough (a first slab takes the frame's cap and half again). Moving the meshes
    /// copies them on the GPU in a submission of its own: the writes queued into the old slab
    /// land first (a queue's writes go at the start of its next submission), the frames drawn
    /// from the old slab were submitted before, and every argument is set again for the new
    /// places before anything draws from the new slab.
    fn place(&mut self, gpu: &Gpu, n: u32) -> u32 {
        if self.slab.buffer.is_some()
            && let Some(at) = self.slab.take(n)
        {
            return at;
        }
        let need = self.slab.used + n;
        let hint = (self.cap / 8 + self.cap / 16) as u32;
        let cap = (need + need / 2).next_power_of_two().max(self.slab.cap).max(hint).max(MIN_SLAB);
        self.buffers += 1;
        let buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("vine packed quads"),
            size: u64::from(cap) * 8,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let mut packed = 0u32;
        if let Some(old) = self.slab.buffer.take() {
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("vine slab move") });
            let mut meshes: Vec<&mut Mesh> = self.meshes.values_mut().collect();
            meshes.sort_unstable_by_key(|m| m.at);
            for m in meshes {
                let len = m.faces.len() as u32;
                encoder.copy_buffer_to_buffer(&old, u64::from(m.at) * 8, &buffer, u64::from(packed) * 8, u64::from(len) * 8);
                m.at = packed;
                packed += len;
            }
            gpu.queue.submit([encoder.finish()]);
        }
        self.slab.buffer = Some(buffer);
        self.slab.cap = cap;
        self.slab.used = packed;
        self.slab.free = BTreeMap::from([(packed, cap - packed)]);
        // Every argument names its mesh's first face: set again.
        for c in self.copies.values() {
            for d in &c.draws {
                let at = self.meshes[&d.key].at;
                self.args.set(c.lap, d.arg, [6, d.range.end - d.range.start, 12 * c.slot + 6 * d.side, at + d.range.start]);
            }
        }
        self.slab.take(n).expect("a slab made for the run")
    }

    /// Only actual writes reach the slab. Place a new mesh just before its
    /// first write so any slab move copies exactly the meshes already there.
    fn write_mesh(&mut self, gpu: &Gpu, faces: &Faces, send: usize) {
        let key = Arc::as_ptr(faces) as usize;
        if !self.meshes.contains_key(&key) {
            let at = self.place(gpu, faces.len() as u32);
            self.mesh_bytes += faces.len() * 8;
            self.meshes.insert(key, Mesh { faces: faces.clone(), sides: side_bounds(faces), at, sent: 0, cells: Coverage::default(), uses: 0, doomed: false });
        }
        let m = self.meshes.get_mut(&key).unwrap();
        let data = bytemuck::cast_slice(faces.as_slice());
        let slab = self.slab.buffer.as_ref().unwrap();
        gpu.queue.write_buffer(slab, u64::from(m.at) * 8 + m.sent as u64, &data[m.sent..m.sent + send]);
        m.sent += send;
    }

    /// Copy `c` set in `slot`: its copy row, its meshes (a mesh never uploaded is written
    /// whole: fixtures install prepared draw lists so), its draws and its coverage rows.
    fn install(&mut self, gpu: &Gpu, c: CopyDraw, lap: u32, slot: u32, cells: &mut Vec<([i32; 3], u8)>) {
        let weight = weight_of(&c);
        let [x, y, z] = c.origin;
        self.table.set_copy(slot, [x, y, z, weight << 2]);
        if self.by_slot.len() <= slot as usize {
            self.by_slot.resize(slot as usize + 1, [0; 3]);
        }
        self.by_slot[slot as usize] = c.origin;
        let layers = || c.layers.iter().enumerate().filter_map(|(side, f)| f.as_ref().filter(|f| !f.is_empty()).map(|f| (side as u32, f)));
        // Every mesh in the slab before any argument names a place in it (placing can move
        // the slab).
        for (_, faces) in layers() {
            let key = Arc::as_ptr(faces) as usize;
            if !self.meshes.contains_key(&key) {
                let at = self.place(gpu, faces.len() as u32);
                let slab = self.slab.buffer.as_ref().unwrap();
                gpu.queue.write_buffer(slab, u64::from(at) * 8, bytemuck::cast_slice(faces.as_slice()));
                self.mesh_bytes += faces.len() * 8;
                self.meshes.insert(key, Mesh { faces: faces.clone(), sides: side_bounds(faces), at, sent: faces.len() * 8, cells: Coverage::default(), uses: 0, doomed: false });
            }
        }
        cells.clear();
        for (side, faces) in layers() {
            let key = Arc::as_ptr(faces) as usize;
            let mesh = self.meshes.get_mut(&key).unwrap();
            debug_assert_eq!(mesh.sent, mesh.faces.len() * 8);
            mesh.uses += 1;
            let Mesh { faces: held, cells: coverage, .. } = mesh;
            cells.extend(coverage.cells(held, &c.ranges).iter().map(|o| ([x + o[0], y + o[1], z + o[2]], 1u8 << side)));
        }
        let built = BuiltCopy::of(&c);
        let draws = self.draws_of(&built.layers, &built.ranges, built.sides, lap, slot);
        cells.sort_unstable();
        let mut merged: Vec<([i32; 3], u8)> = Vec::with_capacity(cells.len());
        for &(cell, side) in cells.iter() {
            match merged.last_mut() {
                Some(last) if last.0 == cell => last.1 |= side,
                _ => merged.push((cell, side)),
            }
        }
        if !self.table.room(merged.len() as u32) {
            self.rehash(merged.len() as u32);
        }
        let rows = merged.iter().map(|&(cell, sides)| self.table.insert(cell, (slot << 2 | u32::from(sides)) as i32)).collect();
        self.copies.insert(c.origin, Placed { slot, lap, built, draws, rows, stamp: self.stamp });
    }

    /// VINE-PREP: a copy's draws (one argument a run, [`side_runs`]): each layer's kept
    /// faces, of the sides it draws. Its meshes are in the slab.
    fn draws_of(&mut self, layers: &[Option<Faces>; 2], ranges: &Option<Ranges>, sides: u8, lap: u32, slot: u32) -> Vec<Draw> {
        let mut draws = Vec::new();
        for (side, faces) in layers.iter().enumerate().filter_map(|(side, f)| f.as_ref().filter(|f| !f.is_empty()).map(|f| (side as u32, f))) {
            let key = Arc::as_ptr(faces) as usize;
            let mesh = &self.meshes[&key];
            let at = mesh.at;
            let mut runs = Vec::new();
            side_runs(mesh.sides.as_ref(), faces.len() as u32, ranges.as_deref().map(|r| &r[..]), sides, |r| runs.push(r));
            for r in runs {
                let arg = self.args.take(lap);
                self.args.set(lap, arg, [6, r.end - r.start, 12 * slot + 6 * side, at + r.start]);
                draws.push(Draw { arg, side, key, range: r });
            }
        }
        draws
    }

    /// VINE-PICK: mesh `key` out of the slab.
    fn free_mesh(&mut self, key: usize) {
        if let Some(m) = self.meshes.remove(&key) {
            self.slab.give(m.at, m.faces.len() as u32);
            self.mesh_bytes -= m.faces.len() * 8;
        }
    }

    /// The hash made again with room for `more` rows; the copies' row lists follow.
    fn rehash(&mut self, more: u32) {
        let moved = self.table.rehash(more);
        for c in self.copies.values_mut() {
            c.rows.clear();
        }
        for (slot, at) in moved {
            if let Some(c) = self.copies.get_mut(&self.by_slot[slot as usize]) {
                c.rows.push(at);
            }
        }
    }

    /// Copy `c`'s draws and coverage rows taken away and its meshes released; its slot kept
    /// for a copy set again in it (`keep_slot`), or freed.
    fn release(&mut self, c: Placed, keep_slot: bool) {
        for d in c.draws {
            self.args.give(c.lap, d.arg);
        }
        for faces in c.built.layers.iter().flatten().filter(|f| !f.is_empty()) {
            let key = Arc::as_ptr(faces) as usize;
            if let Some(m) = self.meshes.get_mut(&key) {
                m.uses -= 1;
                if m.uses == 0 && m.doomed {
                    self.free_mesh(key);
                }
            }
        }
        for at in c.rows {
            self.table.remove(at);
        }
        if !keep_slot {
            self.table.free_slots.push(c.slot);
        }
    }
}

impl MeshCore {
    /// Capture-only inventory of exposed cubes. Several sides of a cube count once.
    pub(crate) fn submitted_vine_cells(&self) -> [[u64; 16]; 3] {
        let mut counts = [[0; 16]; 3];
        let mut seen = FxHashSet::default();
        for c in self.vines.copies.values() {
            // VINE-PREP: a mesh's quads are grouped by side, so a cube's sides lie apart (in
            // several draws of its layer): each cube of a copy's layer counts once.
            seen.clear();
            for d in &c.draws {
                for &[word, _] in self.vines.meshes[&d.key].faces[d.range.start as usize..d.range.end as usize].iter() {
                    if seen.insert((d.side, word & ((1 << 18) - 1))) {
                        counts[((word >> 21) & 3) as usize][((word >> 23) & 15) as usize] += 1;
                    }
                }
            }
        }
        counts
    }

    /// PRESENTER-LEAN: vine sets that changed something, and sets that changed nothing
    /// ([`Self::set_vines`]).
    pub(crate) fn vine_builds(&self) -> (u64, u64) {
        self.vines.builds
    }

    /// PIC-VINES: the draw calls the vine pass records, and the vine buffers made.
    pub(crate) fn vine_meter(&self) -> (u64, u64, SetCounts) {
        (self.vines.calls(), self.vines.buffers, self.vines.last)
    }

    /// VINE-PREP: no set this picture ([`RenderCore::idle_vine_meter`]).
    pub(crate) fn idle_vine_meter(&mut self) {
        self.vines.last = SetCounts::default();
    }

    /// VINE-VRAM: the set of vine allocations this core holds (changes when they are forgotten).
    pub(crate) fn vine_epoch(&self) -> u64 {
        self.vines.epoch
    }

    /// VINE-VRAM: **every packed vine mesh, staged or resident, forgotten**, with the draws
    /// and coverage rows: what a fault in the vine's allocations or uploads may have left
    /// invalid is never drawn again (the slab is dropped and made anew when next needed). The
    /// copy table, the argument buffer and the group stay (a table that could not be grown is
    /// never installed, [`Self::set_vines`]); with no coverage rows nothing reads it, and the
    /// plain marks draw where fine detail was.
    pub(crate) fn forget_vines(&mut self) {
        let v = &mut self.vines;
        v.epoch = next_epoch();
        v.meshes.clear();
        v.mesh_bytes = 0;
        v.slab = Slab::default();
        v.requested.clear();
        v.copies.clear();
        v.by_slot.clear();
        v.table.reset();
        v.args = Args::default();
        v.unconfirmed.clear();
        if let Some(p) = &mut v.patcher {
            (p.cap, p.group) = (0, None);
        }
        v.allocation_left = 0;
    }

    pub(crate) fn begin_vine_uploads(&mut self, cap: usize) {
        self.vines.allocation_left = cap.saturating_sub(self.vines.mesh_bytes);
        self.vines.cap = cap;
    }

    pub(crate) fn plan_vine_uploads(&mut self, cap: usize) -> VineUploadPlan {
        self.begin_vine_uploads(cap);
        let v = &mut self.vines;
        VineUploadPlan {
            epoch: v.epoch,
            meshes: std::mem::take(&mut v.meshes),
            requested: std::mem::take(&mut v.requested),
            allocation_left: v.allocation_left,
            progress: FxHashMap::default(),
            writes: Vec::new(),
        }
    }

    pub(crate) fn apply_vine_uploads(&mut self, gpu: &Gpu, plan: VineUploadPlan) -> bool {
        let v = &mut self.vines;
        if v.epoch != plan.epoch { return false; }
        v.meshes = plan.meshes;
        v.requested = plan.requested;
        v.allocation_left = plan.allocation_left;
        for (faces, send) in plan.writes {
            v.write_mesh(gpu, &faces, send);
        }
        true
    }

    /// A packed mesh into the slab, `budget` bytes of it this frame: whether it is all there,
    /// and the bytes written. A new mesh is charged to the frame's cap and refused (nothing
    /// asked of the device) when it does not fit.
    pub(crate) fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        let v = &mut self.vines;
        let key = Arc::as_ptr(faces) as usize;
        let sent = v.meshes.get(&key).map(|m| m.sent);
        let (done, send) = request_upload(faces, budget, sent, &mut v.allocation_left, &mut v.requested);
        if send != 0 {
            v.write_mesh(gpu, faces, send);
        }
        (done, send)
    }

    /// PIC-VINES: **this frame's vine copies set, changing only what changed** since the last
    /// set: a copy with the same meshes, faces kept, place and lap keeps its draws and
    /// coverage rows (a new fade weight rewrites its one copy row); a new or changed copy sets
    /// its own; a copy not named again is taken away. Meshes no copy draws and the frame did
    /// not ask for leave the slab. The rows and arguments changed are written in runs; the
    /// bytes written. VINE-VRAM: a larger table or argument buffer is made in a fault scope of
    /// its own and installed only when it was made: a refused one hands its fault back (the
    /// caller forgets the vines) and the valid table and group stay bound.
    pub(crate) fn set_vines(&mut self, gpu: &Gpu, copies: Vec<CopyDraw>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        let v = &mut self.vines;
        v.stamp += 1;
        let stamp = v.stamp;
        let mut changed = false;
        let mut cells = Vec::new();
        let mut n = SetCounts::default();
        let at = std::time::Instant::now();
        for c in copies {
            changed |= self.set_copy(gpu, c, &mut cells, &mut n);
        }
        let v = &mut self.vines;
        n.us[0] = at.elapsed().as_micros() as u32;
        let at = std::time::Instant::now();
        let gone: Vec<[i32; 3]> = v.copies.iter().filter(|(_, c)| c.stamp != stamp).map(|(o, _)| *o).collect();
        changed |= !gone.is_empty();
        n.removed = gone.len() as u32;
        for origin in gone {
            let c = v.copies.remove(&origin).unwrap();
            v.release(c, false);
        }
        let (slab, requested, bytes) = (&mut v.slab, &v.requested, &mut v.mesh_bytes);
        v.meshes.retain(|key, m| {
            let keep = m.uses > 0 || requested.contains(key);
            if !keep {
                slab.give(m.at, m.faces.len() as u32);
                *bytes -= m.faces.len() * 8;
            }
            keep
        });
        v.requested.clear();
        n.us[1] = at.elapsed().as_micros() as u32;
        self.finish_set(gpu, changed, n)
    }

    /// VINE-PICK: **only the vine copies that changed set**, in the order given: a copy set
    /// anew ([`CopyChange::Set`], kept as it is when it comes again the same, its weight
    /// rewritten when only that moved) or taken away ([`CopyChange::Gone`]); copies not named
    /// stay as they are. Then the meshes the caller no longer wants (`released`, packed faces
    /// it uploaded) leave the slab, each once no copy draws it. Nothing here visits the
    /// copies or meshes not named. Growth, writes and faults as [`Self::set_vines`].
    pub(crate) fn change_vines(&mut self, gpu: &Gpu, changes: Vec<CopyChange>, released: Vec<Faces>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        self.vines.stamp += 1;
        let mut changed = false;
        let mut cells = Vec::new();
        let mut n = SetCounts::default();
        let at = std::time::Instant::now();
        for change in changes {
            match change {
                CopyChange::Set(c) => changed |= self.set_copy(gpu, c, &mut cells, &mut n),
                CopyChange::Gone(origin) => {
                    let v = &mut self.vines;
                    if let Some(c) = v.copies.remove(&origin) {
                        v.release(c, false);
                        n.removed += 1;
                        changed = true;
                    }
                }
            }
        }
        let v = &mut self.vines;
        n.us[0] = at.elapsed().as_micros() as u32;
        let at = std::time::Instant::now();
        for faces in released {
            let key = Arc::as_ptr(&faces) as usize;
            if let Some(m) = v.meshes.get_mut(&key) {
                m.doomed = true;
                if m.uses == 0 {
                    v.free_mesh(key);
                }
            }
        }
        // The full set's keep-alive list has no use here (each mesh leaves when released).
        v.requested.clear();
        n.us[1] = at.elapsed().as_micros() as u32;
        self.finish_set(gpu, changed, n)
    }

    /// One copy of a set: kept, its weight rewritten, or set anew in its slot. Whether
    /// anything changed.
    fn set_copy(&mut self, gpu: &Gpu, c: CopyDraw, cells: &mut Vec<([i32; 3], u8)>, n: &mut SetCounts) -> bool {
        let wrap_z = self.pipes.wrap_z;
        let v = &mut self.vines;
        let stamp = v.stamp;
        let lap = lap_entry(wrap_z, c.lap.0, c.lap.1);
        let slot = match v.copies.get_mut(&c.origin) {
            Some(old) if old.lap == lap && old.built.same_shape(&c) => {
                old.stamp = stamp;
                let weight = weight_of(&c);
                let resided = old.built.sides != c.sides;
                if old.built.weight == weight && !resided {
                    return false;
                }
                if old.built.weight != weight {
                    old.built.weight = weight;
                    let [x, y, z] = c.origin;
                    v.table.set_copy(old.slot, [x, y, z, weight << 2]);
                    n.weights += 1;
                }
                if resided {
                    // VINE-PREP: other sides face the eye: its arguments only (coverage,
                    // meshes and rows stay).
                    old.built.sides = c.sides;
                    let (slot, draws) = (old.slot, std::mem::take(&mut old.draws));
                    for d in draws {
                        v.args.give(lap, d.arg);
                    }
                    let (layers, ranges) = (old.built.layers.clone(), old.built.ranges.clone());
                    let draws = v.draws_of(&layers, &ranges, c.sides, lap, slot);
                    v.copies.get_mut(&c.origin).unwrap().draws = draws;
                    n.sides += 1;
                }
                return true;
            }
            Some(_) => {
                let old = v.copies.remove(&c.origin).unwrap();
                let slot = old.slot;
                v.release(old, true);
                slot
            }
            None => v.table.take_slot(),
        };
        n.installed += 1;
        v.install(gpu, c, lap, slot, cells);
        true
    }

    /// The end of a set: the table or argument buffer grown (each in a scope of its own), what
    /// was laid out again written whole, room for the scatter; the counts kept for the meter.
    fn finish_set(&mut self, gpu: &Gpu, changed: bool, mut n: SetCounts) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        let v = &mut self.vines;
        if changed {
            v.builds.0 += 1;
        } else {
            v.builds.1 += 1;
        }
        let at = std::time::Instant::now();
        // Growth of the table or the argument buffer, each made in a scope of its own.
        let table_rows = v.table.rows.len();
        if table_rows as u64 * 16 > v.table_buffer.size() {
            v.buffers += 1;
            let ((table, group), fault) = gpu.scoped(|| {
                let table = Vines::table(gpu, table_rows.next_power_of_two());
                let group = Vines::group_of(&table, gpu, &self.pipes, &self.raster_cam, &self.lap_buffer);
                (table, group)
            });
            if let Some(fault) = fault {
                return Err(fault);
            }
            v.table_buffer = table;
            self.glyph_group = group;
            v.table.whole = true;
            if let Some(p) = &mut v.patcher { p.group = None; }
        }
        let arg_count = v.args.cpu.len();
        if arg_count as u64 * 16 > v.args_buffer.size() {
            v.buffers += 1;
            let (args, fault) = gpu.scoped(|| Vines::args_buffer(gpu, arg_count.next_power_of_two()));
            if let Some(fault) = fault {
                return Err(fault);
            }
            v.args_buffer = args;
            v.args.whole = true;
            if let Some(p) = &mut v.patcher { p.group = None; }
        }
        n.bytes = v.write_whole(gpu, &mut n.writes);
        v.patch_room(gpu)?;
        n.us[2] = at.elapsed().as_micros() as u32;
        v.last = n;
        Ok(n.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload_plan(left: usize, existing: &[(&Faces, usize)]) -> VineUploadPlan {
        let meshes = existing.iter().map(|&(faces, sent)| {
            (Arc::as_ptr(faces) as usize, Mesh {
                faces: faces.clone(), sides: None, at: 0, sent,
                cells: Coverage::default(), uses: 0, doomed: false,
            })
        }).collect();
        VineUploadPlan {
            epoch: 1, meshes, allocation_left: left, requested: FxHashSet::default(),
            progress: FxHashMap::default(), writes: Vec::new(),
        }
    }

    #[test]
    fn vine_plan_reserves_whole_meshes_and_keeps_shared_writes_in_order() {
        let a = Arc::new(vec![[1, 0]; 3]);
        let b = Arc::new(vec![[1, 0]; 3]); // equal faces, separate allocation
        let c = Arc::new(vec![[2, 0]; 1]);
        let mut plan = upload_plan(32, &[]);
        assert_eq!(plan.upload(&Arc::new(vec![]), 0), (true, 0));
        assert_eq!(plan.upload(&b, 0), (false, 0));
        assert_eq!(plan.upload(&a, 8), (false, 8));
        assert_eq!(plan.allocation_left, 8);
        assert_eq!(plan.upload(&b, 24), (false, 0));
        assert_eq!(plan.upload(&c, 8), (true, 8));
        assert_eq!(plan.upload(&a.clone(), 0), (false, 0));
        assert_eq!(plan.upload(&a.clone(), 32), (true, 16));
        assert_eq!(plan.upload(&a, 0), (true, 0));
        assert_eq!(plan.allocation_left, 0);
        let writes: Vec<_> = plan.writes.iter().map(|(f, n)| (Arc::as_ptr(f), *n)).collect();
        assert_eq!(writes, [(Arc::as_ptr(&a), 8), (Arc::as_ptr(&c), 8), (Arc::as_ptr(&a), 16)]);
        assert_eq!(plan.requested.len(), 2);
        assert!(!plan.requested.contains(&(Arc::as_ptr(&b) as usize)));
    }

    #[test]
    fn vine_plan_finishes_staged_bytes_at_capacity_without_advancing_the_slab() {
        let staged = Arc::new(vec![[1, 0]; 3]);
        let held = Arc::new(vec![[2, 0]; 1]);
        let mut plan = upload_plan(0, &[(&staged, 8), (&held, 8)]);
        assert_eq!(plan.upload(&held, 0), (true, 0));
        assert_eq!(plan.upload(&Arc::new(vec![[3, 0]]), 8), (false, 0));
        assert_eq!(plan.upload(&staged, 8), (false, 8));
        assert_eq!(plan.upload(&staged, 24), (true, 8));
        assert_eq!(plan.upload(&staged, 8), (true, 0));
        assert_eq!(plan.meshes[&(Arc::as_ptr(&staged) as usize)].sent, 8);
        assert_eq!(plan.requested.len(), 2);
        assert_eq!(plan.writes.len(), 2);
    }

    type Fixture = Vec<([i32; 3], i32, Vec<([i32; 3], u8)>)>;

    /// The coverage a fragment reads, by brute force over every copy's cells: the rank bits of
    /// each side covering the cell at its copy's weight (the rule the sorted rows held).
    fn brute(copies: &Fixture, cell: [i32; 3]) -> u32 {
        copies.iter()
            .flat_map(|(_, w, cells)| cells.iter().filter(|c| c.0 == cell).map(move |c| side_ranks(*w, u32::from(c.1))))
            .fold(0, |a, b| a | b)
    }

    /// The hash read back gives every cell the ranks of the copies covering it, through
    /// inserts that grow it, fade weights that move (one copy row each), removals and a
    /// rehash; a cell no copy covers reads nothing.
    #[test]
    fn coverage_rows_read_back_the_ranks_of_every_covering_copy() {
        let mut t = Table::default();
        let mut copies: Fixture = Vec::new();
        let mut rows: Vec<Vec<u32>> = Vec::new();
        // 300 copies of 40 cells each near their origins; neighbours overlap.
        for i in 0..300i32 {
            let origin = [i % 20 * 3 - 30, i / 60, i / 20 * 3 - 40];
            let cells: Vec<([i32; 3], u8)> = (0..40)
                .map(|k| ([origin[0] + k % 4, origin[1] + k / 16, origin[2] + k / 4 % 4], [1u8, 2, 3][(k % 3) as usize]))
                .collect();
            let slot = t.take_slot();
            assert_eq!(slot, i as u32);
            let weight = i * 7 % 257;
            t.set_copy(slot, [origin[0], origin[1], origin[2], weight << 2]);
            if !t.room(cells.len() as u32) {
                let moved = t.rehash(cells.len() as u32);
                for r in &mut rows {
                    r.clear();
                }
                for (s, at) in moved {
                    rows[s as usize].push(at);
                }
            }
            rows.push(cells.iter().map(|&(c, s)| t.insert(c, (slot << 2 | u32::from(s)) as i32)).collect());
            copies.push((origin, weight, cells));
        }
        let probe = |t: &Table, copies: &Fixture| {
            let mut covered = 0;
            for x in -32..34 {
                for y in 0..7 {
                    for z in -42..-10 {
                        let expected = brute(copies, [x, y, z]);
                        covered += usize::from(expected != 0);
                        assert_eq!(t.ranks_at([x, y, z]), expected, "cell {x},{y},{z}");
                    }
                }
            }
            assert!(covered > 0);
        };
        probe(&t, &copies);
        for i in (0..300).step_by(7) {
            copies[i].1 = (copies[i].1 + 100) % 257;
            let o = copies[i].0;
            t.set_copy(i as u32, [o[0], o[1], o[2], copies[i].1 << 2]);
        }
        probe(&t, &copies);
        for i in (0..300).step_by(3) {
            for &at in &rows[i] {
                t.remove(at);
            }
            rows[i].clear();
            copies[i].2.clear();
        }
        probe(&t, &copies);
        let live = t.live;
        assert_eq!(t.rehash(0).len() as u32, live);
        probe(&t, &copies);
    }

    /// Runs taken and given back merge with their free neighbours, so a slab emptied in any
    /// order is one free run again; first fit passes a run too short; a full slab refuses.
    #[test]
    fn slab_runs_merge_when_released_in_any_order() {
        let mut s = Slab::empty(100);
        let runs: Vec<(u32, u32)> = [10, 20, 5, 30, 35].iter().map(|&n| (s.take(n).unwrap(), n)).collect();
        assert_eq!(runs.iter().map(|r| r.0).collect::<Vec<_>>(), [0, 10, 30, 35, 65]);
        assert_eq!(s.take(1), None, "the slab is full");
        assert_eq!(s.used, 100);
        s.give(10, 20);
        s.give(35, 30);
        assert_eq!(s.take(25), Some(35), "first fit passes a run too short");
        s.give(35, 25);
        for &(at, n) in &[runs[0], runs[2], runs[4]] {
            s.give(at, n);
        }
        assert_eq!(s.used, 0);
        assert_eq!(s.free, BTreeMap::from([(0, 100)]));
    }

    /// Each lap's arguments keep their values and indices while other laps' regions grow and
    /// the buffer is laid out again; a freed argument draws nothing and is reused.
    #[test]
    fn lap_regions_keep_their_arguments_through_growth() {
        let mut a = Args::default();
        let mut set = Vec::new();
        for i in 0..300u32 {
            let lap = [5, 2, 9][(i % 3) as usize];
            let at = a.take(lap);
            a.set(lap, at, [6, i + 1, i, 0]);
            set.push((lap, at, i));
        }
        for &(lap, at, i) in &set {
            let r = &a.regions[&lap];
            assert!(at < r.hw && r.hw <= r.cap);
            assert_eq!(a.cpu[(r.base + at) as usize], [6, i + 1, i, 0]);
        }
        let (lap, at, _) = set[4];
        a.give(lap, at);
        assert_eq!(a.cpu[(a.regions[&lap].base + at) as usize][1], 0);
        assert_eq!(a.take(lap), at);
        let mut bases: Vec<(u32, u32)> = a.regions.values().map(|r| (r.base, r.base + r.cap)).collect();
        bases.sort_unstable();
        assert!(bases.windows(2).all(|w| w[0].1 <= w[1].0), "regions overlap: {bases:?}");
    }

    /// The ranks rule: no weight leaves every rank to side A, a full weight every rank to
    /// side B, and the two sides split the sixteen ranks at every weight.
    #[test]
    fn side_ranks_split_the_sixteen_ranks_by_weight() {
        assert_eq!(side_ranks(0, 1), 0xffff);
        assert_eq!(side_ranks(0, 2), 0);
        assert_eq!(side_ranks(256, 2), 0xffff);
        assert_eq!(side_ranks(256, 1), 0);
        // Weight 128: ranks n with 16 n + 8 < 128 (n = 0..7) to side B.
        assert_eq!(side_ranks(128, 2), 0x00ff);
        for w in 0..=256 {
            assert_eq!(side_ranks(w, 3), 0xffff);
            assert_eq!(side_ranks(w, 1) & side_ranks(w, 2), 0);
        }
    }
}
